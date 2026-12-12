use crate::db::repo::{expand_bundle_siblings, pick_majority_folder, AddonToggleState};
use crate::db::LocalDb;
use crate::error::CoreError;
use crate::ops::toggle_addons_checked;
use l4a_protocol::{
    AddonDirType, AddonFolder, AddonId, AddonOperationOutcome, AppConfig, BundleRecord, FolderId,
    FolderMode, FolderToggleReport, InstallState,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

#[derive(Debug, Clone)]
pub(crate) struct FolderTogglePlan {
    pub folder_id: FolderId,
    pub to_enable: Vec<AddonId>,
    pub to_disable: Vec<AddonId>,
    pub selected_addon_ids: Vec<AddonId>,
    pub skipped_workshop_only: Vec<AddonId>,
    pub remember_updates: Vec<(FolderId, Vec<AddonId>)>,
}

impl FolderTogglePlan {
    fn without_enable(
        folder_id: &FolderId,
        to_disable: Vec<AddonId>,
        skipped_workshop_only: Vec<AddonId>,
        remember_updates: Vec<(FolderId, Vec<AddonId>)>,
    ) -> Self {
        Self {
            folder_id: folder_id.clone(),
            to_enable: Vec::new(),
            to_disable: dedup_preserve(to_disable),
            selected_addon_ids: Vec::new(),
            skipped_workshop_only: dedup_preserve(skipped_workshop_only),
            remember_updates,
        }
    }

    fn skipped_only(folder_id: &FolderId, skipped: Vec<AddonId>) -> Self {
        Self::without_enable(folder_id, Vec::new(), skipped, Vec::new())
    }
}

#[derive(Debug, Clone)]
enum LogicalEntry {
    Addon(AddonId),
    Bundle(Vec<AddonId>),
    Subfolder {
        folder_id: FolderId,
        loading_ids: Vec<AddonId>,
    },
}

impl LogicalEntry {
    fn loading_ids(&self) -> &[AddonId] {
        match self {
            LogicalEntry::Addon(id) => std::slice::from_ref(id),
            LogicalEntry::Bundle(ids) => ids,
            LogicalEntry::Subfolder { loading_ids, .. } => loading_ids,
        }
    }
}

#[derive(Default, Clone, Copy)]
struct SubtreeSelectOpts<'a> {
    reroll_under: Option<&'a HashSet<FolderId>>,
    pinned: Option<&'a HashMap<FolderId, LogicalEntry>>,
    normal_leaf_targets: Option<(&'a FolderId, &'a HashSet<AddonId>)>,
    remembered_filter: Option<&'a HashSet<AddonId>>,
}

struct FolderContext {
    folder_order: Vec<FolderId>,
    folders_by_id: HashMap<FolderId, AddonFolder>,
    remembered_by_folder: HashMap<FolderId, Vec<AddonId>>,
    children_by_parent: HashMap<Option<FolderId>, Vec<FolderId>>,
    addon_folder: HashMap<AddonId, FolderId>,
    addons_by_id: HashMap<AddonId, AddonToggleState>,
    bundles: Vec<BundleRecord>,
}

impl FolderContext {
    fn load(db: &LocalDb) -> Result<Self, CoreError> {
        let (folders_with_remembered, addons_by_id, bundles) = db.load_folder_toggle_data()?;
        let mut folder_order = Vec::with_capacity(folders_with_remembered.len());
        let mut folders_by_id = HashMap::new();
        let mut remembered_by_folder = HashMap::new();
        let mut children_by_parent: HashMap<Option<FolderId>, Vec<FolderId>> = HashMap::new();
        let mut addon_folder: HashMap<AddonId, FolderId> = HashMap::new();

        for (f, remembered) in folders_with_remembered {
            folder_order.push(f.id.clone());
            for aid in &f.addon_ids {
                addon_folder.insert(aid.clone(), f.id.clone());
            }
            children_by_parent
                .entry(f.parent_id.clone())
                .or_default()
                .push(f.id.clone());
            remembered_by_folder.insert(f.id.clone(), remembered);
            folders_by_id.insert(f.id.clone(), f);
        }

        for b in bundles.iter().filter(|b| b.member_addon_ids.len() >= 2) {
            let Some(fid) =
                pick_majority_folder(&b.member_addon_ids, |id| addon_folder.get(id).cloned())
            else {
                continue;
            };
            for aid in &b.member_addon_ids {
                if !addon_folder.contains_key(aid) {
                    if let Some(folder) = folders_by_id.get_mut(&fid) {
                        folder.addon_ids.push(aid.clone());
                        addon_folder.insert(aid.clone(), fid.clone());
                    }
                }
            }
        }

        Ok(Self {
            folder_order,
            folders_by_id,
            remembered_by_folder,
            children_by_parent,
            addon_folder,
            addons_by_id,
            bundles,
        })
    }

    fn is_in_dir(&self, id: &AddonId, dir: AddonDirType) -> bool {
        self.addons_by_id
            .get(id)
            .is_some_and(|(state, d, _)| *state == InstallState::Installed && *d == Some(dir))
    }

    fn is_enabled(&self, id: &AddonId) -> bool {
        self.addons_by_id
            .get(id)
            .is_some_and(|(state, _, en)| *state == InstallState::Installed && *en)
    }

    fn is_single_mode(&self, id: &FolderId) -> bool {
        self.folders_by_id
            .get(id)
            .is_some_and(|f| matches!(f.mode, FolderMode::Single | FolderMode::SingleRandom))
    }

    fn subtree_folder_ids(&self, root_id: &FolderId) -> Vec<FolderId> {
        let mut out = Vec::new();
        let mut queue = VecDeque::from([root_id.clone()]);
        let mut seen = HashSet::from([root_id.clone()]);
        while let Some(curr) = queue.pop_front() {
            out.push(curr.clone());
            if let Some(children) = self.children_by_parent.get(&Some(curr)) {
                for child in children {
                    if seen.insert(child.clone()) {
                        queue.push_back(child.clone());
                    }
                }
            }
        }
        out
    }

    fn subtree_addon_ids(&self, root_id: &FolderId) -> Vec<AddonId> {
        self.subtree_folder_ids(root_id)
            .into_iter()
            .filter_map(|fid| self.folders_by_id.get(&fid))
            .flat_map(|f| f.addon_ids.iter().cloned())
            .collect()
    }

    fn subtree_ids_in_dir(&self, root_id: &FolderId, dir: AddonDirType) -> Vec<AddonId> {
        let mut seen = HashSet::new();
        self.subtree_addon_ids(root_id)
            .into_iter()
            .filter(|aid| self.is_in_dir(aid, dir) && seen.insert(aid.clone()))
            .collect()
    }

    fn bundles_within(&self, pool: &HashSet<AddonId>) -> HashMap<AddonId, Vec<AddonId>> {
        let mut by_member = HashMap::new();
        for b in self
            .bundles
            .iter()
            .filter(|b| b.member_addon_ids.len() >= 2)
        {
            let local: Vec<AddonId> = b
                .member_addon_ids
                .iter()
                .filter(|id| pool.contains(*id))
                .cloned()
                .collect();
            if local.len() >= 2 {
                for m in &local {
                    by_member.insert(m.clone(), local.clone());
                }
            }
        }
        by_member
    }

    fn expand_cohesive_bundle_targets(
        &self,
        folder_id: &FolderId,
        addon_ids: &[AddonId],
    ) -> Vec<AddonId> {
        let pool: HashSet<AddonId> = self.subtree_addon_ids(folder_id).into_iter().collect();
        let scoped: Vec<AddonId> = addon_ids
            .iter()
            .filter(|id| pool.contains(*id))
            .cloned()
            .collect();
        expand_bundle_siblings(&scoped, &self.bundles_within(&pool), &HashSet::new())
    }

    fn logical_entries(&self, folder_id: &FolderId) -> Vec<LogicalEntry> {
        let Some(folder) = self.folders_by_id.get(folder_id) else {
            return Vec::new();
        };
        let direct_loading: Vec<AddonId> = folder
            .addon_ids
            .iter()
            .filter(|id| self.is_in_dir(id, AddonDirType::Loading))
            .cloned()
            .collect();
        let pool: HashSet<AddonId> = direct_loading.iter().cloned().collect();
        let bundle_for_member = self.bundles_within(&pool);

        let mut entries = Vec::new();
        let mut consumed = HashSet::new();
        for aid in &direct_loading {
            if consumed.contains(aid) {
                continue;
            }
            if let Some(members) = bundle_for_member.get(aid) {
                consumed.extend(members.iter().cloned());
                entries.push(LogicalEntry::Bundle(members.clone()));
            } else {
                consumed.insert(aid.clone());
                entries.push(LogicalEntry::Addon(aid.clone()));
            }
        }
        if let Some(children) = self.children_by_parent.get(&Some(folder_id.clone())) {
            for child_id in children {
                let loading_ids = self.subtree_ids_in_dir(child_id, AddonDirType::Loading);
                if !loading_ids.is_empty() {
                    entries.push(LogicalEntry::Subfolder {
                        folder_id: child_id.clone(),
                        loading_ids,
                    });
                }
            }
        }
        entries
    }

    fn ancestors_with_child(&self, folder_id: &FolderId) -> Vec<(FolderId, FolderId)> {
        let mut chain = Vec::new();
        let mut curr = folder_id.clone();
        let mut seen = HashSet::new();
        while let Some(parent) = self
            .folders_by_id
            .get(&curr)
            .and_then(|f| f.parent_id.clone())
        {
            if !seen.insert(parent.clone()) {
                break;
            }
            chain.push((parent.clone(), curr));
            curr = parent;
        }
        chain
    }

    fn outer_lockstep(&self, folder_id: &FolderId) -> Option<FolderId> {
        std::iter::once(folder_id.clone())
            .chain(
                self.ancestors_with_child(folder_id)
                    .into_iter()
                    .map(|(p, _)| p),
            )
            .rfind(|id| {
                self.folders_by_id
                    .get(id)
                    .is_some_and(|f| f.mode == FolderMode::Lockstep)
            })
    }

    fn pin_single_ancestors(
        &self,
        leaf_id: &FolderId,
        stop_at: &FolderId,
        pinned: &mut HashMap<FolderId, LogicalEntry>,
    ) -> bool {
        if leaf_id == stop_at {
            return false;
        }
        let mut pinned_any = false;
        for (anc_id, active_child_id) in self.ancestors_with_child(leaf_id) {
            if self.is_single_mode(&anc_id) {
                pinned_any = true;
                pinned.insert(
                    anc_id.clone(),
                    LogicalEntry::Subfolder {
                        folder_id: active_child_id,
                        loading_ids: Vec::new(),
                    },
                );
            }
            if &anc_id == stop_at {
                break;
            }
        }
        pinned_any
    }

    fn pick_roll_index(&self, entries: &[LogicalEntry], seed: Option<u64>) -> usize {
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

    fn select_enable_targets_for_subtree(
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

    fn record_disabled_single_remembers(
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

    fn finish_disable_plan(&self, scope_id: &FolderId) -> FolderTogglePlan {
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

    fn finish_enable_plan(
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
    let raw = seed_override.unwrap_or_else(|| {
        let b = uuid::Uuid::new_v4().into_bytes();
        u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
    });
    (raw as usize) % len
}

fn dedup_preserve(items: Vec<AddonId>) -> Vec<AddonId> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert(item.clone()))
        .collect()
}

pub(crate) fn plan_toggle_folder(
    db: &LocalDb,
    folder_id: &FolderId,
    enabled: bool,
    rng_seed: Option<u64>,
) -> Result<FolderTogglePlan, CoreError> {
    plan_toggle_folder_with_ctx(&FolderContext::load(db)?, folder_id, enabled, rng_seed)
}

fn plan_toggle_folder_with_ctx(
    ctx: &FolderContext,
    folder_id: &FolderId,
    enabled: bool,
    rng_seed: Option<u64>,
) -> Result<FolderTogglePlan, CoreError> {
    if !ctx.folders_by_id.contains_key(folder_id) {
        return Err(CoreError::NotFound(format!("文件夹不存在: {folder_id}")));
    }
    let scope = ctx
        .outer_lockstep(folder_id)
        .unwrap_or_else(|| folder_id.clone());
    if !enabled {
        return Ok(ctx.finish_disable_plan(&scope));
    }

    let mut pinned = HashMap::new();
    ctx.pin_single_ancestors(folder_id, &scope, &mut pinned);
    let mut active_enable_folders = HashSet::new();
    let mut remember_updates = Vec::new();
    let selected = ctx.select_enable_targets_for_subtree(
        &scope,
        rng_seed,
        SubtreeSelectOpts {
            pinned: (!pinned.is_empty()).then_some(&pinned),
            ..Default::default()
        },
        &mut active_enable_folders,
        &mut remember_updates,
    );
    Ok(ctx.finish_enable_plan(
        &scope,
        selected,
        remember_updates,
        Vec::new(),
        &active_enable_folders,
        true,
    ))
}

pub(crate) fn plan_toggle_addons_in_folder(
    db: &LocalDb,
    folder_id: &FolderId,
    addon_ids: &[AddonId],
    enabled: bool,
) -> Result<FolderTogglePlan, CoreError> {
    let ctx = FolderContext::load(db)?;
    let Some(folder) = ctx.folders_by_id.get(folder_id) else {
        return Err(CoreError::NotFound(format!("文件夹不存在: {folder_id}")));
    };

    let outer_lockstep = ctx.outer_lockstep(folder_id);
    if !enabled && (folder.mode == FolderMode::Lockstep || outer_lockstep.is_some()) {
        return Ok(ctx.finish_disable_plan(outer_lockstep.as_ref().unwrap_or(folder_id)));
    }

    let mut target_loading = Vec::new();
    let mut skipped_workshop_only = Vec::new();
    for aid in ctx.expand_cohesive_bundle_targets(folder_id, addon_ids) {
        if ctx.is_in_dir(&aid, AddonDirType::Loading) {
            target_loading.push(aid);
        } else if ctx.is_in_dir(&aid, AddonDirType::Workshop) && ctx.is_enabled(&aid) != enabled {
            skipped_workshop_only.push(aid);
        }
    }
    target_loading = dedup_preserve(target_loading);

    if !enabled {
        let to_disable: Vec<AddonId> = target_loading
            .into_iter()
            .filter(|id| ctx.is_enabled(id))
            .collect();
        let mut remember_updates = Vec::new();
        ctx.record_disabled_single_remembers(&to_disable, &mut remember_updates);
        return Ok(FolderTogglePlan::without_enable(
            folder_id,
            to_disable,
            skipped_workshop_only,
            remember_updates,
        ));
    }

    if target_loading.is_empty() {
        if folder.mode == FolderMode::Lockstep && skipped_workshop_only.is_empty() {
            return plan_toggle_folder_with_ctx(&ctx, folder_id, true, None);
        }
        return Ok(FolderTogglePlan::skipped_only(
            outer_lockstep.as_ref().unwrap_or(folder_id),
            skipped_workshop_only,
        ));
    }

    let first_target = &target_loading[0];
    let leaf_id = ctx.addon_folder.get(first_target).unwrap_or(folder_id);
    let leaf_lockstep = ctx.outer_lockstep(leaf_id);
    let leaf_is_single = ctx.is_single_mode(leaf_id);

    if leaf_lockstep.is_none() && !leaf_is_single && leaf_id == folder_id {
        return Ok(ctx.finish_enable_plan(
            folder_id,
            target_loading,
            Vec::new(),
            skipped_workshop_only,
            &HashSet::new(),
            false,
        ));
    }

    let scope = leaf_lockstep.as_ref().unwrap_or(folder_id);
    let mut pinned = HashMap::new();
    if leaf_is_single {
        if let Some(entry) = ctx
            .logical_entries(leaf_id)
            .into_iter()
            .find(|e| e.loading_ids().contains(first_target))
        {
            pinned.insert(leaf_id.clone(), entry);
        }
    }
    let has_single_between = ctx.pin_single_ancestors(leaf_id, scope, &mut pinned);
    let target_set: HashSet<AddonId> = target_loading.iter().cloned().collect();
    let normal_leaf_targets = (!leaf_is_single
        && has_single_between
        && ctx
            .folders_by_id
            .get(leaf_id)
            .is_some_and(|f| f.mode == FolderMode::Normal))
    .then_some((leaf_id, &target_set));

    let mut active_enable_folders = HashSet::new();
    let mut remember_updates = Vec::new();
    let selected = ctx.select_enable_targets_for_subtree(
        scope,
        None,
        SubtreeSelectOpts {
            pinned: (!pinned.is_empty()).then_some(&pinned),
            normal_leaf_targets,
            ..Default::default()
        },
        &mut active_enable_folders,
        &mut remember_updates,
    );
    Ok(ctx.finish_enable_plan(
        scope,
        selected,
        remember_updates,
        skipped_workshop_only,
        &active_enable_folders,
        true,
    ))
}

pub(crate) fn plan_roll_random_folder(
    db: &LocalDb,
    folder_id: &FolderId,
    rng_seed: Option<u64>,
) -> Result<FolderTogglePlan, CoreError> {
    let ctx = FolderContext::load(db)?;
    let Some(folder) = ctx.folders_by_id.get(folder_id) else {
        return Err(CoreError::NotFound(format!("文件夹不存在: {folder_id}")));
    };
    if matches!(folder.mode, FolderMode::Normal | FolderMode::Lockstep) {
        return Err(CoreError::InvalidInput(format!(
            "仅单选或随机单选文件夹支持随机抽取: {folder_id}"
        )));
    }

    let entries = ctx.logical_entries(folder_id);
    if entries.is_empty() {
        let skipped = ctx
            .subtree_ids_in_dir(folder_id, AddonDirType::Workshop)
            .into_iter()
            .filter(|id| ctx.is_enabled(id))
            .collect();
        return Ok(FolderTogglePlan::skipped_only(folder_id, skipped));
    }

    let scope = ctx
        .outer_lockstep(folder_id)
        .unwrap_or_else(|| folder_id.clone());
    let chosen_idx = ctx.pick_roll_index(&entries, rng_seed);
    let mut pinned = HashMap::from([(folder_id.clone(), entries[chosen_idx].clone())]);
    ctx.pin_single_ancestors(folder_id, &scope, &mut pinned);
    let reroll_set: HashSet<FolderId> = ctx.subtree_folder_ids(folder_id).into_iter().collect();

    let mut active_enable_folders = HashSet::new();
    let mut remember_updates = Vec::new();
    let selected = ctx.select_enable_targets_for_subtree(
        &scope,
        rng_seed,
        SubtreeSelectOpts {
            reroll_under: Some(&reroll_set),
            pinned: Some(&pinned),
            ..Default::default()
        },
        &mut active_enable_folders,
        &mut remember_updates,
    );
    Ok(ctx.finish_enable_plan(
        &scope,
        selected,
        remember_updates,
        Vec::new(),
        &active_enable_folders,
        true,
    ))
}

pub(crate) fn execute_folder_toggle_plan(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    plan: FolderTogglePlan,
    check: impl FnMut(&AddonId) -> Result<(), CoreError>,
) -> Result<FolderToggleReport, CoreError> {
    let enable_set: HashSet<AddonId> = plan.to_enable.iter().cloned().collect();
    let toggles = plan
        .to_disable
        .iter()
        .map(|id| (id, false))
        .chain(plan.to_enable.iter().map(|id| (id, true)));
    let batch = toggle_addons_checked(db, config, image_cache_dir, toggles, false, check)?;

    let (mut enabled_count, mut disabled_count) = (0, 0);
    for item in batch
        .items
        .iter()
        .filter(|i| i.outcome == AddonOperationOutcome::Applied)
    {
        if enable_set.contains(&item.addon_id) {
            enabled_count += 1;
        } else {
            disabled_count += 1;
        }
    }
    if !batch
        .items
        .iter()
        .any(|i| matches!(i.outcome, AddonOperationOutcome::Failed { .. }))
    {
        for (fid, remembered) in &plan.remember_updates {
            db.set_folder_last_enabled(fid, remembered)?;
        }
    }

    Ok(FolderToggleReport {
        folder_id: plan.folder_id,
        enabled_count,
        disabled_count,
        selected_addon_ids: plan.selected_addon_ids,
        skipped_workshop_only: plan.skipped_workshop_only,
        batch,
    })
}
