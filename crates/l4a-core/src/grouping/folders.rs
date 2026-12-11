use crate::db::repo::{expand_bundle_siblings, pick_majority_folder, AddonToggleState};
use crate::db::LocalDb;
use crate::error::CoreError;
use crate::ops::toggle_addons_checked;
use l4a_protocol::{
    AddonDirType, AddonFolder, AddonId, AddonOperationOutcome, AppConfig, BundleRecord, FolderId,
    FolderMode, FolderToggleReport, InstallState, WorkshopId,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

/// 将已追踪的 Steam 合集一键导入为文件夹（单事务原子执行，自动补全多包整合全部分包）。
pub fn import_collection_to_folder(
    db: &LocalDb,
    collection_id: WorkshopId,
    parent_id: Option<&FolderId>,
) -> Result<AddonFolder, CoreError> {
    db.import_collection_to_folder(collection_id, parent_id)
}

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

struct FolderContext {
    folders_by_id: HashMap<FolderId, AddonFolder>,
    remembered_by_folder: HashMap<FolderId, Vec<AddonId>>,
    children_by_parent: HashMap<Option<FolderId>, Vec<FolderId>>,
    addons_by_id: HashMap<AddonId, AddonToggleState>,
    bundles: Vec<BundleRecord>,
}

impl FolderContext {
    fn load(db: &LocalDb) -> Result<Self, CoreError> {
        let (folders_with_remembered, addons_by_id, bundles) = db.load_folder_toggle_data()?;
        let mut folders_by_id = HashMap::new();
        let mut remembered_by_folder = HashMap::new();
        let mut children_by_parent: HashMap<Option<FolderId>, Vec<FolderId>> = HashMap::new();
        let mut organized: HashMap<AddonId, FolderId> = HashMap::new();

        for (f, remembered) in folders_with_remembered {
            for aid in &f.addon_ids {
                organized.insert(aid.clone(), f.id.clone());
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
                pick_majority_folder(&b.member_addon_ids, |id| organized.get(id).cloned())
            else {
                continue;
            };
            for aid in &b.member_addon_ids {
                if !organized.contains_key(aid) {
                    if let Some(folder) = folders_by_id.get_mut(&fid) {
                        folder.addon_ids.push(aid.clone());
                        organized.insert(aid.clone(), fid.clone());
                    }
                }
            }
        }

        Ok(Self {
            folders_by_id,
            remembered_by_folder,
            children_by_parent,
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

    fn subtree_ids_in_dir(&self, root_id: &FolderId, dir: AddonDirType) -> Vec<AddonId> {
        let mut seen = HashSet::new();
        self.subtree_folder_ids(root_id)
            .into_iter()
            .filter_map(|fid| self.folders_by_id.get(&fid))
            .flat_map(|f| f.addon_ids.iter().cloned())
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
        let pool: HashSet<AddonId> = self
            .subtree_folder_ids(folder_id)
            .into_iter()
            .filter_map(|fid| self.folders_by_id.get(&fid))
            .flat_map(|f| f.addon_ids.iter().cloned())
            .collect();
        expand_bundle_siblings(addon_ids, &self.bundles_within(&pool), &HashSet::new())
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
        reroll_random: bool,
        pinned: Option<&HashMap<FolderId, LogicalEntry>>,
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
                reroll_random,
                pinned,
                remember_updates,
            ),
        }
    }

    fn select_enable_targets_for_subtree(
        &self,
        folder_id: &FolderId,
        rng_seed: Option<u64>,
        reroll_random: bool,
        pinned: Option<&HashMap<FolderId, LogicalEntry>>,
        remember_updates: &mut Vec<(FolderId, Vec<AddonId>)>,
    ) -> Vec<AddonId> {
        let Some(folder) = self.folders_by_id.get(folder_id) else {
            return Vec::new();
        };
        if let Some(entry) = pinned.and_then(|m| m.get(folder_id)) {
            let branch =
                self.expand_logical_entry(entry, rng_seed, reroll_random, pinned, remember_updates);
            remember_updates.push((folder_id.clone(), branch.clone()));
            return branch;
        }

        match folder.mode {
            FolderMode::Normal | FolderMode::Lockstep => {
                let mut selected: Vec<AddonId> = folder
                    .addon_ids
                    .iter()
                    .filter(|id| self.is_in_dir(id, AddonDirType::Loading))
                    .cloned()
                    .collect();
                if let Some(children) = self.children_by_parent.get(&Some(folder_id.clone())) {
                    for child_id in children {
                        selected.extend(self.select_enable_targets_for_subtree(
                            child_id,
                            derive_sub_seed(rng_seed, child_id.as_str()),
                            reroll_random,
                            pinned,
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
                let chosen_idx = if reroll_random && folder.mode == FolderMode::SingleRandom {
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
                    reroll_random,
                    pinned,
                    remember_updates,
                );
                remember_updates.push((folder_id.clone(), branch.clone()));
                branch
            }
        }
    }

    fn collect_ancestor_exclusions(
        &self,
        folder_id: &FolderId,
        selected: &[AddonId],
        to_disable: &mut Vec<AddonId>,
        remember_updates: &mut Vec<(FolderId, Vec<AddonId>)>,
    ) {
        let selected_set: HashSet<&AddonId> = selected.iter().collect();
        for (ancestor_id, active_child_id) in self.ancestors_with_child(folder_id) {
            if !self.is_single_mode(&ancestor_id) {
                continue;
            }
            if let Some(ancestor) = self.folders_by_id.get(&ancestor_id) {
                for aid in &ancestor.addon_ids {
                    if self.is_in_dir(aid, AddonDirType::Loading)
                        && self.is_enabled(aid)
                        && !selected_set.contains(aid)
                    {
                        to_disable.push(aid.clone());
                    }
                }
            }
            if let Some(children) = self.children_by_parent.get(&Some(ancestor_id.clone())) {
                for sib_id in children.iter().filter(|id| *id != &active_child_id) {
                    for aid in self.subtree_ids_in_dir(sib_id, AddonDirType::Loading) {
                        if self.is_enabled(&aid) && !selected_set.contains(&aid) {
                            to_disable.push(aid);
                        }
                    }
                }
            }
            if !selected.is_empty() {
                remember_updates.push((ancestor_id, selected.to_vec()));
            }
        }
    }

    fn collect_disable_ancestor_remembers(
        &self,
        folder_id: &FolderId,
        to_disable: &[AddonId],
        remember_updates: &mut Vec<(FolderId, Vec<AddonId>)>,
    ) {
        let disable_set: HashSet<&AddonId> = to_disable.iter().collect();
        for (ancestor_id, active_child_id) in self.ancestors_with_child(folder_id) {
            if !self.is_single_mode(&ancestor_id) {
                continue;
            }
            let branch_active: Vec<AddonId> = self
                .subtree_ids_in_dir(&active_child_id, AddonDirType::Loading)
                .into_iter()
                .filter(|id| self.is_enabled(id))
                .collect();
            if !branch_active.is_empty() && branch_active.iter().all(|id| disable_set.contains(id))
            {
                remember_updates.push((ancestor_id, branch_active));
            }
        }
    }

    fn finish_enable_plan(
        &self,
        scope_folder_id: &FolderId,
        selected_addon_ids: Vec<AddonId>,
        mut remember_updates: Vec<(FolderId, Vec<AddonId>)>,
        skipped_workshop_only: Vec<AddonId>,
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
            for aid in self.subtree_ids_in_dir(scope_folder_id, AddonDirType::Loading) {
                if self.is_enabled(&aid) && !selected_set.contains(&aid) {
                    to_disable.push(aid);
                }
            }
        }
        self.collect_ancestor_exclusions(
            scope_folder_id,
            &selected_addon_ids,
            &mut to_disable,
            &mut remember_updates,
        );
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
    let skipped_workshop_only: Vec<AddonId> = ctx
        .subtree_ids_in_dir(folder_id, AddonDirType::Workshop)
        .into_iter()
        .filter(|id| ctx.is_enabled(id) != enabled)
        .collect();

    if !enabled {
        let mut remember_updates = Vec::new();
        for fid in ctx.subtree_folder_ids(folder_id) {
            if ctx.is_single_mode(&fid) {
                let active: Vec<AddonId> = ctx
                    .subtree_ids_in_dir(&fid, AddonDirType::Loading)
                    .into_iter()
                    .filter(|id| ctx.is_enabled(id))
                    .collect();
                if !active.is_empty() {
                    remember_updates.push((fid, active));
                }
            }
        }
        let to_disable: Vec<AddonId> = ctx
            .subtree_ids_in_dir(folder_id, AddonDirType::Loading)
            .into_iter()
            .filter(|id| ctx.is_enabled(id))
            .collect();
        ctx.collect_disable_ancestor_remembers(folder_id, &to_disable, &mut remember_updates);
        return Ok(FolderTogglePlan::without_enable(
            folder_id,
            to_disable,
            skipped_workshop_only,
            remember_updates,
        ));
    }

    let mut remember_updates = Vec::new();
    let selected = ctx.select_enable_targets_for_subtree(
        folder_id,
        rng_seed,
        false,
        None,
        &mut remember_updates,
    );
    Ok(ctx.finish_enable_plan(
        folder_id,
        selected,
        remember_updates,
        skipped_workshop_only,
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

    let outer_lockstep = std::iter::once(folder_id.clone())
        .chain(
            ctx.ancestors_with_child(folder_id)
                .into_iter()
                .map(|(p, _)| p),
        )
        .rfind(|id| {
            ctx.folders_by_id
                .get(id)
                .is_some_and(|f| f.mode == FolderMode::Lockstep)
        });
    if folder.mode == FolderMode::Lockstep || (!enabled && outer_lockstep.is_some()) {
        return plan_toggle_folder_with_ctx(
            &ctx,
            outer_lockstep.as_ref().unwrap_or(folder_id),
            enabled,
            None,
        );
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

    if enabled {
        if target_loading.is_empty() {
            return Ok(FolderTogglePlan::skipped_only(
                folder_id,
                skipped_workshop_only,
            ));
        }
        if outer_lockstep.is_none() && folder.mode == FolderMode::Normal {
            return Ok(ctx.finish_enable_plan(
                folder_id,
                target_loading,
                Vec::new(),
                skipped_workshop_only,
                false,
            ));
        }
        let scope = outer_lockstep.as_ref().unwrap_or(folder_id);
        let mut pinned = HashMap::new();
        if ctx.is_single_mode(folder_id) {
            pinned.insert(folder_id.clone(), LogicalEntry::Bundle(target_loading));
        }
        if outer_lockstep.is_some() {
            for (anc_id, active_child_id) in ctx.ancestors_with_child(folder_id) {
                if &anc_id == scope {
                    break;
                }
                if ctx.is_single_mode(&anc_id) {
                    pinned.insert(
                        anc_id,
                        LogicalEntry::Subfolder {
                            folder_id: active_child_id,
                            loading_ids: Vec::new(),
                        },
                    );
                }
            }
        }
        let expect_ws_enabled = outer_lockstep.is_none();
        for wid in ctx.subtree_ids_in_dir(scope, AddonDirType::Workshop) {
            if ctx.is_enabled(&wid) == expect_ws_enabled {
                skipped_workshop_only.push(wid);
            }
        }
        let mut remember_updates = Vec::new();
        let selected = ctx.select_enable_targets_for_subtree(
            scope,
            None,
            false,
            Some(&pinned),
            &mut remember_updates,
        );
        return Ok(ctx.finish_enable_plan(
            scope,
            selected,
            remember_updates,
            skipped_workshop_only,
            true,
        ));
    }

    let to_disable: Vec<AddonId> = target_loading
        .into_iter()
        .filter(|id| ctx.is_enabled(id))
        .collect();
    let mut remember_updates = Vec::new();
    if !to_disable.is_empty() {
        if ctx.is_single_mode(folder_id) {
            remember_updates.push((folder_id.clone(), to_disable.clone()));
        }
        ctx.collect_disable_ancestor_remembers(folder_id, &to_disable, &mut remember_updates);
    }
    Ok(FolderTogglePlan::without_enable(
        folder_id,
        to_disable,
        skipped_workshop_only,
        remember_updates,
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
    let skipped_workshop_only: Vec<AddonId> = ctx
        .subtree_ids_in_dir(folder_id, AddonDirType::Workshop)
        .into_iter()
        .filter(|id| ctx.is_enabled(id))
        .collect();
    if entries.is_empty() {
        return Ok(FolderTogglePlan::skipped_only(
            folder_id,
            skipped_workshop_only,
        ));
    }

    let chosen_idx = ctx.pick_roll_index(&entries, rng_seed);
    let mut remember_updates = Vec::new();
    let selected = dedup_preserve(ctx.expand_logical_entry(
        &entries[chosen_idx],
        rng_seed,
        true,
        None,
        &mut remember_updates,
    ));
    remember_updates.push((folder_id.clone(), selected.clone()));
    Ok(ctx.finish_enable_plan(
        folder_id,
        selected,
        remember_updates,
        skipped_workshop_only,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::scan_workspace;
    use l4a_protocol::AddonDirType::{Loading, Workshop};
    use l4a_protocol::FolderMode::{Lockstep, Normal, Single, SingleRandom};
    use l4a_protocol::{
        AddonSummary, BundleId, BundleKind, FolderDeletePolicy, SaveFolderRequest,
        TrackedCollectionRecord, WorkshopItemStatus,
    };
    use std::collections::BTreeMap;
    use std::fs;
    use std::slice::from_ref;
    use tempfile::tempdir;

    fn make_addon(wid_num: u64, dir: AddonDirType, enabled: bool) -> AddonSummary {
        let wid = WorkshopId::new(wid_num).unwrap();
        let label = format!("ws:{wid_num}");
        AddonSummary {
            id: AddonId::from_workshop_id(wid),
            workshop_id: Some(wid),
            title: label.clone(),
            addon_title: Some(label.clone()),
            workshop_title: Some(label),
            author: None,
            version: None,
            categories: vec![],
            maps: vec![],
            files_count: 1,
            file_size: 128,
            install_state: InstallState::Installed,
            primary_dir: Some(dir),
            current_path: None,
            current_file_name: Some(format!("{wid_num}.vpk")),
            enabled,
            has_dummy_bypass: false,
            content_hash: None,
            local_time_updated: None,
            remote_time_updated: None,
            update_available: false,
            remote_status: WorkshopItemStatus::Active,
            cover_image: None,
            local_cover_image: None,
            addon_info: BTreeMap::new(),
            dependencies: vec![],
        }
    }

    fn seed_addons<const N: usize>(
        db: &LocalDb,
        specs: [(u64, AddonDirType, bool); N],
    ) -> [AddonId; N] {
        specs.map(|(wid, dir, en)| {
            let a = make_addon(wid, dir, en);
            db.upsert_addon(&a).unwrap();
            a.id
        })
    }

    fn setup_db() -> (tempfile::TempDir, LocalDb) {
        let dir = tempdir().expect("tempdir");
        let db = LocalDb::open(&dir.path().join("test.db")).expect("open db");
        (dir, db)
    }

    fn mk_folder(
        db: &LocalDb,
        parent: Option<&FolderId>,
        name: &str,
        mode: FolderMode,
    ) -> AddonFolder {
        db.save_folder(&SaveFolderRequest {
            id: None,
            parent_id: parent.cloned(),
            name: name.into(),
            mode,
            color: None,
            note: String::new(),
            sort_order: None,
        })
        .unwrap()
    }

    fn folder_addons(db: &LocalDb, id: &FolderId) -> Vec<AddonId> {
        db.get_folder(id).unwrap().unwrap().addon_ids
    }

    fn mk_bundle(id: &str, members: Vec<AddonId>) -> BundleRecord {
        BundleRecord {
            id: BundleId::new(id).unwrap(),
            name: id.into(),
            kind: BundleKind::CampaignParts,
            locked: false,
            member_addon_ids: members,
            maps: vec![],
            cover_image: None,
        }
    }

    #[test]
    fn folder_tree_crud_cycle_rejection_sort_rebasing_and_delete_cleanup() {
        let (_tmp, db) = setup_db();
        let [a1, a2] = seed_addons(&db, [(1, Loading, true), (2, Loading, true)]);

        let root = mk_folder(&db, None, "Campaigns", Normal);
        let sib = mk_folder(&db, Some(&root.id), "Existing", Normal);
        let child = mk_folder(&db, Some(&root.id), "Coop", Normal);
        let grand1 = mk_folder(&db, Some(&child.id), "Alpha", Normal);
        let grand2 = mk_folder(&db, Some(&child.id), "Beta", Normal);

        assert!(db.move_folder(&root.id, Some(&grand1.id), None).is_err());
        db.move_addons_to_folder(from_ref(&a1), Some(&child.id))
            .unwrap();
        db.move_addons_to_folder(from_ref(&a2), Some(&grand1.id))
            .unwrap();

        db.delete_folder(&child.id, FolderDeletePolicy::PromoteChildren)
            .unwrap();
        let folders = db.list_folders().unwrap();
        let sib_after = folders.iter().find(|f| f.id == sib.id).unwrap();
        let g1_after = folders.iter().find(|f| f.id == grand1.id).unwrap();
        let g2_after = folders.iter().find(|f| f.id == grand2.id).unwrap();
        assert_eq!(g1_after.parent_id.as_ref(), Some(&root.id));
        assert!(g1_after.sort_order > sib_after.sort_order);
        assert_eq!(g2_after.sort_order, g1_after.sort_order + 1);

        db.delete_addon_record(&a1).unwrap();
        assert!(!folder_addons(&db, &root.id).contains(&a1));

        db.delete_folder(&root.id, FolderDeletePolicy::UngroupSubtree)
            .unwrap();
        assert!(db.list_folders().unwrap().is_empty());
        assert_eq!(db.list_addons().unwrap().len(), 1);
    }

    #[test]
    fn single_and_random_modes_treat_bundles_atomically_and_guard_workshop_targets() {
        let (_tmp, db) = setup_db();
        let [b1, b2, solo, ws_only] = seed_addons(
            &db,
            [
                (101, Loading, true),
                (102, Loading, true),
                (201, Loading, false),
                (301, Workshop, false),
            ],
        );

        let folder = mk_folder(&db, None, "Campaign Slot", SingleRandom);
        db.set_folder_addons(&folder.id, &[b1.clone(), solo.clone(), ws_only.clone()])
            .unwrap();
        db.save_bundle(&mk_bundle("bundle:camp", vec![b1.clone(), b2.clone()]))
            .unwrap();
        assert!(folder_addons(&db, &folder.id).contains(&b2));

        db.move_addons_to_folder(from_ref(&b1), None).unwrap();
        assert!(!folder_addons(&db, &folder.id).contains(&b2));
        let added = db
            .set_folder_addons(&folder.id, &[b1.clone(), solo.clone(), ws_only.clone()])
            .unwrap();
        assert!(added.addon_ids.contains(&b2));
        let removed = db
            .set_folder_addons(&folder.id, &[b2.clone(), solo.clone(), ws_only.clone()])
            .unwrap();
        assert!(!removed.addon_ids.contains(&b2));
        db.move_addons_to_folder(from_ref(&b1), Some(&folder.id))
            .unwrap();
        assert!(folder_addons(&db, &folder.id).contains(&b2));

        let ws_plan =
            plan_toggle_addons_in_folder(&db, &folder.id, from_ref(&ws_only), true).unwrap();
        assert!(ws_plan.to_enable.is_empty() && ws_plan.to_disable.is_empty());
        assert_eq!(ws_plan.skipped_workshop_only, vec![ws_only]);

        let roll1 = plan_roll_random_folder(&db, &folder.id, Some(0)).unwrap();
        assert_eq!(roll1.to_enable, vec![solo.clone()]);
        assert_eq!(roll1.to_disable, vec![b1.clone(), b2.clone()]);

        seed_addons(
            &db,
            [
                (101, Loading, false),
                (102, Loading, false),
                (201, Loading, true),
            ],
        );
        db.set_folder_last_enabled(&folder.id, from_ref(&solo))
            .unwrap();

        let part_plan = plan_toggle_addons_in_folder(&db, &folder.id, from_ref(&b1), true).unwrap();
        assert_eq!(part_plan.to_enable, vec![b1.clone(), b2.clone()]);
        assert_eq!(part_plan.to_disable, vec![solo.clone()]);

        let normal = mk_folder(&db, None, "Plain", Normal);
        assert!(plan_roll_random_folder(&db, &normal.id, Some(0)).is_err());

        let outer_rand = mk_folder(&db, None, "Outer Rand", SingleRandom);
        db.move_folder(&folder.id, Some(&outer_rand.id), None)
            .unwrap();
        let nested_roll = plan_roll_random_folder(&db, &outer_rand.id, Some(0)).unwrap();
        assert_eq!(nested_roll.to_enable, vec![b1, b2]);
        assert_eq!(nested_roll.to_disable, vec![solo.clone()]);

        db.upsert_addon(&make_addon(201, Loading, false)).unwrap();
        assert_eq!(
            plan_toggle_folder(&db, &folder.id, true, None)
                .unwrap()
                .selected_addon_ids,
            vec![solo]
        );
    }

    #[test]
    fn lockstep_parent_with_single_child_and_ancestor_single_exclusion() {
        let (_tmp, db) = setup_db();
        let [a1, theme, skin_a, skin_b] = seed_addons(
            &db,
            [
                (1, Loading, true),
                (2, Loading, false),
                (3, Loading, false),
                (4, Loading, false),
            ],
        );

        let parent = mk_folder(&db, None, "Survivor Pack", Single);
        let pack_a = mk_folder(&db, Some(&parent.id), "Pack A", Normal);
        let pack_b = mk_folder(&db, Some(&parent.id), "Pack B", Lockstep);
        let slot = mk_folder(&db, Some(&pack_b.id), "Slot", Single);
        db.set_folder_addons(&pack_a.id, from_ref(&a1)).unwrap();
        db.set_folder_addons(&pack_b.id, from_ref(&theme)).unwrap();
        db.set_folder_addons(&slot.id, &[skin_a, skin_b.clone()])
            .unwrap();

        let off_a = plan_toggle_addons_in_folder(&db, &pack_a.id, from_ref(&a1), false).unwrap();
        assert_eq!(off_a.remember_updates, vec![(parent.id, vec![a1.clone()])]);

        let pick_b = plan_toggle_addons_in_folder(&db, &slot.id, from_ref(&skin_b), true).unwrap();
        assert_eq!(pick_b.to_enable, vec![theme.clone(), skin_b.clone()]);
        assert_eq!(pick_b.to_disable, vec![a1]);

        seed_addons(
            &db,
            [(1, Loading, false), (2, Loading, true), (4, Loading, true)],
        );
        let off_pack =
            plan_toggle_addons_in_folder(&db, &pack_b.id, from_ref(&theme), false).unwrap();
        assert_eq!(off_pack.to_disable, vec![theme, skin_b.clone()]);
        assert!(off_pack.remember_updates.contains(&(slot.id, vec![skin_b])));
    }

    #[test]
    fn execute_plan_disables_before_enabling_and_skips_remember_on_failure() {
        let dir = tempdir().unwrap();
        let (loading, workshop, cache) = (
            dir.path().join("loading"),
            dir.path().join("workshop"),
            dir.path().join("cache"),
        );
        for p in [&loading, &workshop, &cache] {
            fs::create_dir_all(p).unwrap();
        }
        for (name, title) in [("old.vpk", "Old Skin"), ("new.vpk.disabled", "New Skin")] {
            l4a_vpk::write_vpk(
                loading.join(name),
                &[l4a_vpk::VpkFileToWrite {
                    ext: "txt".into(),
                    path: String::new(),
                    filename: "addoninfo".into(),
                    content: format!(r#""AddonInfo" {{ "addontitle" "{title}" }}"#).into_bytes(),
                }],
            )
            .unwrap();
        }

        let db = LocalDb::open(&dir.path().join("exec.db")).unwrap();
        let cfg = AppConfig {
            loading_dir: loading.to_string_lossy().into_owned(),
            workshop_dir: workshop.to_string_lossy().into_owned(),
            ..Default::default()
        };
        scan_workspace(&db, &cfg, &cache).unwrap();

        let addons = db.list_addons().unwrap();
        let old_id = addons.iter().find(|a| a.enabled).unwrap().id.clone();
        let new_id = addons.iter().find(|a| !a.enabled).unwrap().id.clone();
        let slot = mk_folder(&db, None, "M16", Single);
        db.set_folder_addons(&slot.id, &[old_id.clone(), new_id.clone()])
            .unwrap();
        db.set_folder_last_enabled(&slot.id, from_ref(&old_id))
            .unwrap();

        let plan = plan_toggle_addons_in_folder(&db, &slot.id, from_ref(&new_id), true).unwrap();
        let report = execute_folder_toggle_plan(&db, &cfg, &cache, plan, |id| {
            (id != &old_id)
                .then_some(())
                .ok_or_else(|| CoreError::Conflict("locked".into()))
        })
        .unwrap();

        assert_eq!(report.batch.items[0].addon_id, old_id);
        assert!(matches!(
            report.batch.items[0].outcome,
            AddonOperationOutcome::Failed { .. }
        ));
        assert_eq!(
            report.batch.items[1].outcome,
            AddonOperationOutcome::NotAttempted
        );
        assert!(loading.join("old.vpk").is_file() && loading.join("new.vpk.disabled").is_file());

        fs::rename(loading.join("old.vpk"), loading.join("old.vpk.disabled")).unwrap();
        scan_workspace(&db, &cfg, &cache).unwrap();
        assert_eq!(
            plan_toggle_folder(&db, &slot.id, true, None)
                .unwrap()
                .selected_addon_ids,
            vec![old_id]
        );
    }

    #[test]
    fn import_collection_to_folder_pulls_full_bundles_and_reuses_existing_folder() {
        let (_tmp, db) = setup_db();
        let [p1, p2] = seed_addons(&db, [(501, Loading, true), (502, Loading, true)]);
        db.save_bundle(&mk_bundle("bundle:501", vec![p1.clone(), p2.clone()]))
            .unwrap();

        let col_id = WorkshopId::new(9999).unwrap();
        db.save_tracked_collection(&TrackedCollectionRecord {
            collection_id: col_id,
            title: "Coop Favorites".into(),
            description: None,
            member_workshop_ids: vec![WorkshopId::new(501).unwrap()],
            auto_sync: true,
            last_synced_at: None,
            removed_upstream_ids: vec![],
        })
        .unwrap();

        let imported = import_collection_to_folder(&db, col_id, None).unwrap();
        assert!(imported.addon_ids.contains(&p1) && imported.addon_ids.contains(&p2));
        assert_eq!(
            import_collection_to_folder(&db, col_id, None).unwrap().id,
            imported.id
        );
        assert_eq!(db.list_folders().unwrap().len(), 1);
    }
}
