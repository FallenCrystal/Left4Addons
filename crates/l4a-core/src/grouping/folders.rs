use crate::db::LocalDb;
use crate::error::CoreError;
use crate::ops::toggle_addons_checked;
use l4a_protocol::{
    AddonDirType, AddonFolder, AddonId, AddonOperationOutcome, AddonSummary, AppConfig,
    BundleRecord, FolderDeletePolicy, FolderId, FolderMode, FolderToggleReport, InstallState,
    SaveFolderRequest, WorkshopId,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

pub fn save_folder(db: &LocalDb, req: SaveFolderRequest) -> Result<AddonFolder, CoreError> {
    db.save_folder(&req)
}

pub fn move_folder(
    db: &LocalDb,
    folder_id: &FolderId,
    parent_id: Option<&FolderId>,
    sort_order: Option<i32>,
) -> Result<AddonFolder, CoreError> {
    db.move_folder(folder_id, parent_id, sort_order)
}

pub fn delete_folder(
    db: &LocalDb,
    folder_id: &FolderId,
    policy: FolderDeletePolicy,
) -> Result<(), CoreError> {
    db.delete_folder(folder_id, policy)
}

pub fn move_addons_to_folder(
    db: &LocalDb,
    addon_ids: &[AddonId],
    target_folder_id: Option<&FolderId>,
) -> Result<(), CoreError> {
    db.move_addons_to_folder(addon_ids, target_folder_id)
}

pub fn set_folder_addons(
    db: &LocalDb,
    folder_id: &FolderId,
    addon_ids: &[AddonId],
) -> Result<AddonFolder, CoreError> {
    db.set_folder_addons(folder_id, addon_ids)
}

/// 将已追踪的 Steam 合集一键导入为文件夹：
/// - 若目标父目录下已存在同名文件夹则复用，否则新建；
/// - 将合集内已安装/已记录的本地组件放入该文件夹；
/// - 若其中某组件属于某个多包整合（Bundle），会自动把该整合包的其余分包一并移入，避免拆散战役多包。
pub fn import_collection_to_folder(
    db: &LocalDb,
    collection_id: WorkshopId,
    parent_id: Option<&FolderId>,
) -> Result<AddonFolder, CoreError> {
    let collection = db
        .list_tracked_collections()?
        .into_iter()
        .find(|c| c.collection_id == collection_id)
        .ok_or_else(|| CoreError::NotFound(format!("未找到追踪合集 #{collection_id}")))?;

    let existing_folders = db.list_folders()?;
    let target_name = collection.title.trim();
    let reused = existing_folders
        .into_iter()
        .find(|f| f.parent_id.as_ref() == parent_id && f.name.eq_ignore_ascii_case(target_name));

    let folder = if let Some(existing) = reused {
        existing
    } else {
        db.save_folder(&SaveFolderRequest {
            id: None,
            parent_id: parent_id.cloned(),
            name: if target_name.is_empty() {
                format!("Collection #{collection_id}")
            } else {
                target_name.to_string()
            },
            mode: FolderMode::Normal,
            color: None,
            note: format!("Steam Collection #{collection_id}"),
            sort_order: None,
        })?
    };

    let addons = db.list_addons()?;
    let bundles = db.list_bundles()?;
    let wid_to_addon: HashMap<WorkshopId, AddonId> = addons
        .iter()
        .filter_map(|a| a.workshop_id.map(|w| (w, a.id.clone())))
        .collect();

    let mut bundle_by_member: HashMap<AddonId, Vec<AddonId>> = HashMap::new();
    for b in &bundles {
        if b.member_addon_ids.len() >= 2 {
            for aid in &b.member_addon_ids {
                bundle_by_member.insert(aid.clone(), b.member_addon_ids.clone());
            }
        }
    }

    let mut to_move = Vec::new();
    let mut seen = HashSet::new();
    for wid in &collection.member_workshop_ids {
        let Some(aid) = wid_to_addon.get(wid) else {
            continue;
        };
        if let Some(members) = bundle_by_member.get(aid) {
            for member in members {
                if seen.insert(member.clone()) {
                    to_move.push(member.clone());
                }
            }
        } else if seen.insert(aid.clone()) {
            to_move.push(aid.clone());
        }
    }

    if !to_move.is_empty() {
        db.move_addons_to_folder(&to_move, Some(&folder.id))?;
    }

    db.get_folder(&folder.id)?
        .ok_or_else(|| CoreError::NotFound(format!("文件夹不存在: {}", folder.id)))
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
    fn loading_ids(&self) -> Vec<AddonId> {
        match self {
            LogicalEntry::Addon(id) => vec![id.clone()],
            LogicalEntry::Bundle(ids) => ids.clone(),
            LogicalEntry::Subfolder { loading_ids, .. } => loading_ids.clone(),
        }
    }
}

struct FolderContext {
    folders_by_id: HashMap<FolderId, AddonFolder>,
    children_by_parent: HashMap<Option<FolderId>, Vec<FolderId>>,
    addons_by_id: HashMap<AddonId, AddonSummary>,
    bundles: Vec<BundleRecord>,
}

impl FolderContext {
    fn load(db: &LocalDb) -> Result<Self, CoreError> {
        let folders = db.list_folders()?;
        let addons = db.list_addons()?;
        let bundles = db.list_bundles()?;

        let mut folders_by_id = HashMap::new();
        let mut children_by_parent: HashMap<Option<FolderId>, Vec<FolderId>> = HashMap::new();
        for f in folders {
            children_by_parent
                .entry(f.parent_id.clone())
                .or_default()
                .push(f.id.clone());
            folders_by_id.insert(f.id.clone(), f);
        }
        let addons_by_id = addons.into_iter().map(|a| (a.id.clone(), a)).collect();

        Ok(Self {
            folders_by_id,
            children_by_parent,
            addons_by_id,
            bundles,
        })
    }

    fn is_installed_loading(&self, id: &AddonId) -> bool {
        self.addons_by_id.get(id).is_some_and(|a| {
            a.install_state == InstallState::Installed
                && a.primary_dir == Some(AddonDirType::Loading)
        })
    }

    fn is_installed_workshop(&self, id: &AddonId) -> bool {
        self.addons_by_id.get(id).is_some_and(|a| {
            a.install_state == InstallState::Installed
                && a.primary_dir == Some(AddonDirType::Workshop)
        })
    }

    fn is_enabled(&self, id: &AddonId) -> bool {
        self.addons_by_id
            .get(id)
            .is_some_and(|a| a.install_state == InstallState::Installed && a.enabled)
    }

    fn subtree_folder_ids(&self, root_id: &FolderId) -> Vec<FolderId> {
        let mut out = Vec::new();
        let mut queue = VecDeque::new();
        let mut seen = HashSet::new();
        if seen.insert(root_id.clone()) {
            queue.push_back(root_id.clone());
        }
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

    fn subtree_loading_ids(&self, root_id: &FolderId) -> Vec<AddonId> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for fid in self.subtree_folder_ids(root_id) {
            if let Some(folder) = self.folders_by_id.get(&fid) {
                for aid in &folder.addon_ids {
                    if self.is_installed_loading(aid) && seen.insert(aid.clone()) {
                        out.push(aid.clone());
                    }
                }
            }
        }
        out
    }

    fn subtree_workshop_ids(&self, root_id: &FolderId) -> Vec<AddonId> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for fid in self.subtree_folder_ids(root_id) {
            if let Some(folder) = self.folders_by_id.get(&fid) {
                for aid in &folder.addon_ids {
                    if self.is_installed_workshop(aid) && seen.insert(aid.clone()) {
                        out.push(aid.clone());
                    }
                }
            }
        }
        out
    }

    /// 列出文件夹内的逻辑可选单元（多包整合内的多个分包合并为一个原子单元；含有效组件的子文件夹作为单个单元）。
    fn logical_entries(&self, folder_id: &FolderId) -> Vec<LogicalEntry> {
        let Some(folder) = self.folders_by_id.get(folder_id) else {
            return Vec::new();
        };

        let direct_loading: Vec<AddonId> = folder
            .addon_ids
            .iter()
            .filter(|id| self.is_installed_loading(id))
            .cloned()
            .collect();
        let direct_set: HashSet<&AddonId> = direct_loading.iter().collect();

        // Map direct loading members to their bundle if at least 2 members of that bundle live here.
        let mut bundle_for_member: HashMap<AddonId, Vec<AddonId>> = HashMap::new();
        for b in &self.bundles {
            let local_members: Vec<AddonId> = b
                .member_addon_ids
                .iter()
                .filter(|id| direct_set.contains(id))
                .cloned()
                .collect();
            if local_members.len() >= 2 {
                for m in &local_members {
                    bundle_for_member.insert(m.clone(), local_members.clone());
                }
            }
        }

        let mut entries = Vec::new();
        let mut consumed: HashSet<AddonId> = HashSet::new();

        for aid in &direct_loading {
            if consumed.contains(aid) {
                continue;
            }
            if let Some(members) = bundle_for_member.get(aid) {
                for m in members {
                    consumed.insert(m.clone());
                }
                entries.push(LogicalEntry::Bundle(members.clone()));
            } else {
                consumed.insert(aid.clone());
                entries.push(LogicalEntry::Addon(aid.clone()));
            }
        }

        if let Some(children) = self.children_by_parent.get(&Some(folder_id.clone())) {
            for child_id in children {
                let child_loading = self.subtree_loading_ids(child_id);
                if !child_loading.is_empty() {
                    entries.push(LogicalEntry::Subfolder {
                        folder_id: child_id.clone(),
                        loading_ids: child_loading,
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
        while let Some(folder) = self.folders_by_id.get(&curr) {
            let Some(ref parent) = folder.parent_id else {
                break;
            };
            if !seen.insert(parent.clone()) {
                break;
            }
            chain.push((parent.clone(), curr.clone()));
            curr = parent.clone();
        }
        chain
    }

    /// 递归计算启用某子树时应启用的托管组件集合（严格遵守任意后代 Single / SingleRandom 文件夹的单选规则）。
    fn select_enable_targets_for_subtree(
        &self,
        db: &LocalDb,
        folder_id: &FolderId,
        rng_seed: Option<u64>,
        selected: &mut Vec<AddonId>,
        remember_updates: &mut Vec<(FolderId, Vec<AddonId>)>,
    ) {
        let Some(folder) = self.folders_by_id.get(folder_id) else {
            return;
        };

        match folder.mode {
            FolderMode::Normal | FolderMode::Lockstep => {
                for aid in &folder.addon_ids {
                    if self.is_installed_loading(aid) {
                        selected.push(aid.clone());
                    }
                }
                if let Some(children) = self.children_by_parent.get(&Some(folder_id.clone())) {
                    for child_id in children {
                        self.select_enable_targets_for_subtree(
                            db,
                            child_id,
                            rng_seed,
                            selected,
                            remember_updates,
                        );
                    }
                }
            }
            FolderMode::Single | FolderMode::SingleRandom => {
                let entries = self.logical_entries(folder_id);
                if entries.is_empty() {
                    return;
                }
                // 1. Prefer an already-enabled entry (keeps user's active choice).
                let active_idx = entries
                    .iter()
                    .position(|e| e.loading_ids().iter().any(|id| self.is_enabled(id)));

                // 2. Otherwise restore last remembered selection if still present.
                let remembered_idx = if active_idx.is_none() {
                    let remembered: HashSet<AddonId> = db
                        .get_folder_last_enabled(folder_id)
                        .unwrap_or_default()
                        .into_iter()
                        .collect();
                    if remembered.is_empty() {
                        None
                    } else {
                        entries
                            .iter()
                            .position(|e| e.loading_ids().iter().any(|id| remembered.contains(id)))
                    }
                } else {
                    None
                };

                // 3. Otherwise pick random (SingleRandom) or first (Single).
                let chosen_idx = active_idx.or(remembered_idx).unwrap_or_else(|| {
                    if folder.mode == FolderMode::SingleRandom {
                        pick_index(entries.len(), rng_seed)
                    } else {
                        0
                    }
                });

                let mut branch_selected = Vec::new();
                match &entries[chosen_idx] {
                    LogicalEntry::Addon(id) => branch_selected.push(id.clone()),
                    LogicalEntry::Bundle(ids) => branch_selected.extend(ids.iter().cloned()),
                    LogicalEntry::Subfolder {
                        folder_id: child_id,
                        ..
                    } => {
                        self.select_enable_targets_for_subtree(
                            db,
                            child_id,
                            rng_seed,
                            &mut branch_selected,
                            remember_updates,
                        );
                    }
                }
                remember_updates.push((folder_id.clone(), branch_selected.clone()));
                selected.extend(branch_selected);
            }
        }
    }

    /// 若任意祖先文件夹为单选模式，则在启用当前分支时关闭该祖先下的其他兄弟分支。
    fn collect_ancestor_exclusions(
        &self,
        folder_id: &FolderId,
        selected: &[AddonId],
        to_disable: &mut Vec<AddonId>,
        remember_updates: &mut Vec<(FolderId, Vec<AddonId>)>,
    ) {
        let selected_set: HashSet<&AddonId> = selected.iter().collect();
        for (ancestor_id, active_child_id) in self.ancestors_with_child(folder_id) {
            let Some(ancestor) = self.folders_by_id.get(&ancestor_id) else {
                continue;
            };
            if !matches!(ancestor.mode, FolderMode::Single | FolderMode::SingleRandom) {
                continue;
            }
            // Disable all direct loading addons in ancestor
            for aid in &ancestor.addon_ids {
                if self.is_installed_loading(aid)
                    && self.is_enabled(aid)
                    && !selected_set.contains(aid)
                {
                    to_disable.push(aid.clone());
                }
            }
            // Disable all sibling subtrees under ancestor
            if let Some(children) = self.children_by_parent.get(&Some(ancestor_id.clone())) {
                for sib_id in children {
                    if sib_id == &active_child_id {
                        continue;
                    }
                    for aid in self.subtree_loading_ids(sib_id) {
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
}

fn pick_index(len: usize, seed_override: Option<u64>) -> usize {
    if len <= 1 {
        return 0;
    }
    let raw = match seed_override {
        Some(seed) => seed,
        None => {
            let bytes = uuid::Uuid::new_v4().into_bytes();
            u64::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ])
        }
    };
    (raw as usize) % len
}

fn dedup_preserve(items: Vec<AddonId>) -> Vec<AddonId> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

pub(crate) fn plan_toggle_folder(
    db: &LocalDb,
    folder_id: &FolderId,
    enabled: bool,
    rng_seed: Option<u64>,
) -> Result<FolderTogglePlan, CoreError> {
    let ctx = FolderContext::load(db)?;
    if !ctx.folders_by_id.contains_key(folder_id) {
        return Err(CoreError::NotFound(format!("文件夹不存在: {folder_id}")));
    }

    let subtree_loading = ctx.subtree_loading_ids(folder_id);
    let subtree_workshop = ctx.subtree_workshop_ids(folder_id);
    let mut skipped_workshop_only = Vec::new();
    for wid_aid in &subtree_workshop {
        if ctx.is_enabled(wid_aid) != enabled {
            skipped_workshop_only.push(wid_aid.clone());
        }
    }

    let mut to_enable = Vec::new();
    let mut to_disable = Vec::new();
    let mut selected_addon_ids = Vec::new();
    let mut remember_updates = Vec::new();

    if !enabled {
        // Remember active choices on any Single/SingleRandom folder in the subtree before disabling.
        for fid in ctx.subtree_folder_ids(folder_id) {
            if let Some(f) = ctx.folders_by_id.get(&fid) {
                if matches!(f.mode, FolderMode::Single | FolderMode::SingleRandom) {
                    let active: Vec<AddonId> = ctx
                        .subtree_loading_ids(&fid)
                        .into_iter()
                        .filter(|id| ctx.is_enabled(id))
                        .collect();
                    if !active.is_empty() {
                        remember_updates.push((fid, active));
                    }
                }
            }
        }
        for aid in subtree_loading {
            if ctx.is_enabled(&aid) {
                to_disable.push(aid);
            }
        }
    } else {
        ctx.select_enable_targets_for_subtree(
            db,
            folder_id,
            rng_seed,
            &mut selected_addon_ids,
            &mut remember_updates,
        );
        selected_addon_ids = dedup_preserve(selected_addon_ids);
        let selected_set: HashSet<&AddonId> = selected_addon_ids.iter().collect();

        for aid in &selected_addon_ids {
            if !ctx.is_enabled(aid) {
                to_enable.push(aid.clone());
            }
        }
        // Any enabled addon in subtree NOT selected (e.g. healing a conflict in a Single subfolder) gets disabled.
        for aid in &subtree_loading {
            if ctx.is_enabled(aid) && !selected_set.contains(aid) {
                to_disable.push(aid.clone());
            }
        }
        ctx.collect_ancestor_exclusions(
            folder_id,
            &selected_addon_ids,
            &mut to_disable,
            &mut remember_updates,
        );
    }

    Ok(FolderTogglePlan {
        folder_id: folder_id.clone(),
        to_enable: dedup_preserve(to_enable),
        to_disable: dedup_preserve(to_disable),
        selected_addon_ids,
        skipped_workshop_only: dedup_preserve(skipped_workshop_only),
        remember_updates,
    })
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

    let mut target_loading = Vec::new();
    let mut skipped_workshop_only = Vec::new();
    for aid in addon_ids {
        if ctx.is_installed_loading(aid) {
            target_loading.push(aid.clone());
        } else if ctx.is_installed_workshop(aid) && ctx.is_enabled(aid) != enabled {
            skipped_workshop_only.push(aid.clone());
        }
    }
    target_loading = dedup_preserve(target_loading);

    let mut to_enable = Vec::new();
    let mut to_disable = Vec::new();
    let mut selected_addon_ids = Vec::new();
    let mut remember_updates = Vec::new();

    match folder.mode {
        FolderMode::Normal => {
            if enabled {
                selected_addon_ids = target_loading.clone();
                for aid in &target_loading {
                    if !ctx.is_enabled(aid) {
                        to_enable.push(aid.clone());
                    }
                }
                ctx.collect_ancestor_exclusions(
                    folder_id,
                    &selected_addon_ids,
                    &mut to_disable,
                    &mut remember_updates,
                );
            } else {
                for aid in &target_loading {
                    if ctx.is_enabled(aid) {
                        to_disable.push(aid.clone());
                    }
                }
            }
        }
        FolderMode::Lockstep => {
            // Toggling any item inside a Lockstep folder toggles the entire folder's loading addons together.
            let all_loading = ctx.subtree_loading_ids(folder_id);
            for wid_aid in ctx.subtree_workshop_ids(folder_id) {
                if ctx.is_enabled(&wid_aid) != enabled {
                    skipped_workshop_only.push(wid_aid);
                }
            }
            if enabled {
                selected_addon_ids = all_loading.clone();
                for aid in &all_loading {
                    if !ctx.is_enabled(aid) {
                        to_enable.push(aid.clone());
                    }
                }
                ctx.collect_ancestor_exclusions(
                    folder_id,
                    &selected_addon_ids,
                    &mut to_disable,
                    &mut remember_updates,
                );
            } else {
                for aid in &all_loading {
                    if ctx.is_enabled(aid) {
                        to_disable.push(aid.clone());
                    }
                }
            }
        }
        FolderMode::Single | FolderMode::SingleRandom => {
            let subtree_loading = ctx.subtree_loading_ids(folder_id);
            if enabled {
                selected_addon_ids = target_loading.clone();
                let target_set: HashSet<&AddonId> = target_loading.iter().collect();
                for aid in &target_loading {
                    if !ctx.is_enabled(aid) {
                        to_enable.push(aid.clone());
                    }
                }
                for aid in &subtree_loading {
                    if ctx.is_enabled(aid) && !target_set.contains(aid) {
                        to_disable.push(aid.clone());
                    }
                }
                for wid_aid in ctx.subtree_workshop_ids(folder_id) {
                    if ctx.is_enabled(&wid_aid) && !target_set.contains(&wid_aid) {
                        skipped_workshop_only.push(wid_aid);
                    }
                }
                if !selected_addon_ids.is_empty() {
                    remember_updates.push((folder_id.clone(), selected_addon_ids.clone()));
                }
                ctx.collect_ancestor_exclusions(
                    folder_id,
                    &selected_addon_ids,
                    &mut to_disable,
                    &mut remember_updates,
                );
            } else {
                let active: Vec<AddonId> = target_loading
                    .iter()
                    .filter(|id| ctx.is_enabled(id))
                    .cloned()
                    .collect();
                if !active.is_empty() {
                    remember_updates.push((folder_id.clone(), active.clone()));
                }
                to_disable = active;
            }
        }
    }

    Ok(FolderTogglePlan {
        folder_id: folder_id.clone(),
        to_enable: dedup_preserve(to_enable),
        to_disable: dedup_preserve(to_disable),
        selected_addon_ids,
        skipped_workshop_only: dedup_preserve(skipped_workshop_only),
        remember_updates,
    })
}

pub(crate) fn plan_roll_random_folder(
    db: &LocalDb,
    folder_id: &FolderId,
    rng_seed: Option<u64>,
) -> Result<FolderTogglePlan, CoreError> {
    let ctx = FolderContext::load(db)?;
    if !ctx.folders_by_id.contains_key(folder_id) {
        return Err(CoreError::NotFound(format!("文件夹不存在: {folder_id}")));
    }

    let entries = ctx.logical_entries(folder_id);
    let subtree_loading = ctx.subtree_loading_ids(folder_id);
    if entries.is_empty() {
        return Ok(FolderTogglePlan {
            folder_id: folder_id.clone(),
            to_enable: Vec::new(),
            to_disable: Vec::new(),
            selected_addon_ids: Vec::new(),
            skipped_workshop_only: ctx
                .subtree_workshop_ids(folder_id)
                .into_iter()
                .filter(|id| ctx.is_enabled(id))
                .collect(),
            remember_updates: Vec::new(),
        });
    }

    // Prefer picking an entry that is not currently active so rolling visibly switches items when possible.
    let inactive_indices: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.loading_ids().iter().any(|id| ctx.is_enabled(id)))
        .map(|(i, _)| i)
        .collect();

    let chosen_idx = if entries.len() >= 2 && !inactive_indices.is_empty() {
        inactive_indices[pick_index(inactive_indices.len(), rng_seed)]
    } else {
        pick_index(entries.len(), rng_seed)
    };

    let mut selected_addon_ids = Vec::new();
    let mut remember_updates = Vec::new();
    match &entries[chosen_idx] {
        LogicalEntry::Addon(id) => selected_addon_ids.push(id.clone()),
        LogicalEntry::Bundle(ids) => selected_addon_ids.extend(ids.iter().cloned()),
        LogicalEntry::Subfolder {
            folder_id: child_id,
            ..
        } => {
            ctx.select_enable_targets_for_subtree(
                db,
                child_id,
                rng_seed,
                &mut selected_addon_ids,
                &mut remember_updates,
            );
        }
    }
    selected_addon_ids = dedup_preserve(selected_addon_ids);
    let selected_set: HashSet<&AddonId> = selected_addon_ids.iter().collect();

    let mut to_enable = Vec::new();
    let mut to_disable = Vec::new();
    for aid in &selected_addon_ids {
        if !ctx.is_enabled(aid) {
            to_enable.push(aid.clone());
        }
    }
    for aid in &subtree_loading {
        if ctx.is_enabled(aid) && !selected_set.contains(aid) {
            to_disable.push(aid.clone());
        }
    }
    remember_updates.push((folder_id.clone(), selected_addon_ids.clone()));
    ctx.collect_ancestor_exclusions(
        folder_id,
        &selected_addon_ids,
        &mut to_disable,
        &mut remember_updates,
    );

    let skipped_workshop_only: Vec<AddonId> = ctx
        .subtree_workshop_ids(folder_id)
        .into_iter()
        .filter(|id| ctx.is_enabled(id) && !selected_set.contains(id))
        .collect();

    Ok(FolderTogglePlan {
        folder_id: folder_id.clone(),
        to_enable: dedup_preserve(to_enable),
        to_disable: dedup_preserve(to_disable),
        selected_addon_ids,
        skipped_workshop_only: dedup_preserve(skipped_workshop_only),
        remember_updates,
    })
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
        .to_enable
        .iter()
        .map(|id| (id, true))
        .chain(plan.to_disable.iter().map(|id| (id, false)));
    let batch = toggle_addons_checked(db, config, image_cache_dir, toggles, false, check)?;

    let mut enabled_count = 0;
    let mut disabled_count = 0;
    for item in &batch.items {
        if item.outcome == AddonOperationOutcome::Applied {
            if enable_set.contains(&item.addon_id) {
                enabled_count += 1;
            } else {
                disabled_count += 1;
            }
        }
    }

    for (fid, remembered) in &plan.remember_updates {
        let _ = db.set_folder_last_enabled(fid, remembered);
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
    use l4a_protocol::{
        AddonId, AddonSummary, BundleId, BundleKind, BundleRecord, FolderDeletePolicy, FolderMode,
        InstallState, SaveFolderRequest, TrackedCollectionRecord, WorkshopId, WorkshopItemStatus,
    };
    use std::collections::BTreeMap;
    use tempfile::tempdir;

    fn make_addon(wid_num: u64, dir: AddonDirType, enabled: bool) -> AddonSummary {
        let wid = WorkshopId::new(wid_num).unwrap();
        let id = AddonId::from_workshop_id(wid);
        let label = format!("ws:{wid_num}");
        AddonSummary {
            id,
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

    fn setup_db() -> (tempfile::TempDir, LocalDb) {
        let dir = tempdir().expect("tempdir");
        let db = LocalDb::open(&dir.path().join("test.db")).expect("open db");
        (dir, db)
    }

    #[test]
    fn folder_tree_crud_cycle_rejection_and_delete_policies() {
        let (_tmp, db) = setup_db();
        let a1 = make_addon(1, AddonDirType::Loading, true);
        let a2 = make_addon(2, AddonDirType::Loading, true);
        db.upsert_addon(&a1).unwrap();
        db.upsert_addon(&a2).unwrap();

        let root = save_folder(
            &db,
            SaveFolderRequest {
                id: None,
                parent_id: None,
                name: "Campaigns".into(),
                mode: FolderMode::Normal,
                color: Some("#246A4D".into()),
                note: "".into(),
                sort_order: Some(0),
            },
        )
        .unwrap();
        let child = save_folder(
            &db,
            SaveFolderRequest {
                id: None,
                parent_id: Some(root.id.clone()),
                name: "Coop".into(),
                mode: FolderMode::Normal,
                color: None,
                note: "".into(),
                sort_order: Some(0),
            },
        )
        .unwrap();
        let grand = save_folder(
            &db,
            SaveFolderRequest {
                id: None,
                parent_id: Some(child.id.clone()),
                name: "Night".into(),
                mode: FolderMode::Normal,
                color: None,
                note: "".into(),
                sort_order: Some(0),
            },
        )
        .unwrap();

        // Cycle rejection: cannot move root under its own descendant
        assert!(move_folder(&db, &root.id, Some(&grand.id), None).is_err());

        move_addons_to_folder(&db, std::slice::from_ref(&a1.id), Some(&child.id)).unwrap();
        move_addons_to_folder(&db, std::slice::from_ref(&a2.id), Some(&grand.id)).unwrap();

        // PromoteChildren: deleting `child` promotes `grand` and `a1` up to `root`
        delete_folder(&db, &child.id, FolderDeletePolicy::PromoteChildren).unwrap();
        let folders = db.list_folders().unwrap();
        assert_eq!(folders.len(), 2);
        let root_after = folders.iter().find(|f| f.id == root.id).unwrap();
        let grand_after = folders.iter().find(|f| f.id == grand.id).unwrap();
        assert_eq!(grand_after.parent_id.as_ref(), Some(&root.id));
        assert!(root_after.addon_ids.contains(&a1.id));
        assert!(grand_after.addon_ids.contains(&a2.id));

        // UngroupSubtree: deleting `root` deletes `grand` too and ungroups both addons
        delete_folder(&db, &root.id, FolderDeletePolicy::UngroupSubtree).unwrap();
        assert!(db.list_folders().unwrap().is_empty());
        // Addons themselves remain untouched in the database
        assert_eq!(db.list_addons().unwrap().len(), 2);
    }

    #[test]
    fn single_and_random_modes_treat_bundles_atomically_and_remember_selection() {
        let (_tmp, db) = setup_db();
        let b1 = make_addon(101, AddonDirType::Loading, true);
        let b2 = make_addon(102, AddonDirType::Loading, true);
        let solo = make_addon(201, AddonDirType::Loading, false);
        let ws_only = make_addon(301, AddonDirType::Workshop, true);
        for a in [&b1, &b2, &solo, &ws_only] {
            db.upsert_addon(a).unwrap();
        }

        db.save_bundle(&BundleRecord {
            id: BundleId::new("bundle:camp").unwrap(),
            name: "Two-Part Campaign".into(),
            kind: BundleKind::CampaignParts,
            locked: false,
            member_addon_ids: vec![b1.id.clone(), b2.id.clone()],
            maps: vec![],
            cover_image: None,
        })
        .unwrap();

        let folder = save_folder(
            &db,
            SaveFolderRequest {
                id: None,
                parent_id: None,
                name: "Campaign Slot".into(),
                mode: FolderMode::SingleRandom,
                color: None,
                note: "".into(),
                sort_order: None,
            },
        )
        .unwrap();
        set_folder_addons(
            &db,
            &folder.id,
            &[
                b1.id.clone(),
                b2.id.clone(),
                solo.id.clone(),
                ws_only.id.clone(),
            ],
        )
        .unwrap();

        // Roll random while bundle (b1+b2) is active -> switches to inactive `solo`, disables BOTH parts of bundle, skips workshop item!
        let roll1 = plan_roll_random_folder(&db, &folder.id, Some(0)).unwrap();
        assert_eq!(roll1.selected_addon_ids, vec![solo.id.clone()]);
        assert_eq!(roll1.to_enable, vec![solo.id.clone()]);
        assert_eq!(roll1.to_disable, vec![b1.id.clone(), b2.id.clone()]);
        assert_eq!(roll1.skipped_workshop_only, vec![ws_only.id.clone()]);

        // Simulate applying roll1 (now `solo` is enabled, `b1`/`b2` disabled)
        db.upsert_addon(&make_addon(101, AddonDirType::Loading, false))
            .unwrap();
        db.upsert_addon(&make_addon(102, AddonDirType::Loading, false))
            .unwrap();
        db.upsert_addon(&make_addon(201, AddonDirType::Loading, true))
            .unwrap();
        db.set_folder_last_enabled(&folder.id, std::slice::from_ref(&solo.id))
            .unwrap();

        // Roll again -> picks the 2-part bundle atomically and enables BOTH b1 and b2!
        let roll2 = plan_roll_random_folder(&db, &folder.id, Some(0)).unwrap();
        assert_eq!(roll2.selected_addon_ids, vec![b1.id.clone(), b2.id.clone()]);
        assert_eq!(roll2.to_enable, vec![b1.id.clone(), b2.id.clone()]);
        assert_eq!(roll2.to_disable, vec![solo.id.clone()]);

        // Disable folder -> remembers `solo`, disables it
        let off_plan = plan_toggle_folder(&db, &folder.id, false, None).unwrap();
        assert_eq!(off_plan.to_disable, vec![solo.id.clone()]);
        assert_eq!(
            off_plan.remember_updates,
            vec![(folder.id.clone(), vec![solo.id.clone()])]
        );
        db.upsert_addon(&make_addon(201, AddonDirType::Loading, false))
            .unwrap();
        db.set_folder_last_enabled(&folder.id, std::slice::from_ref(&solo.id))
            .unwrap();

        // Re-enable folder -> restores remembered `solo` (does NOT enable all items)
        let on_plan = plan_toggle_folder(&db, &folder.id, true, None).unwrap();
        assert_eq!(on_plan.selected_addon_ids, vec![solo.id.clone()]);
        assert_eq!(on_plan.to_enable, vec![solo.id.clone()]);
    }

    #[test]
    fn lockstep_and_ancestor_single_exclusion_work_across_nested_folders() {
        let (_tmp, db) = setup_db();
        let a1 = make_addon(1, AddonDirType::Loading, true);
        let a2 = make_addon(2, AddonDirType::Loading, false);
        let a3 = make_addon(3, AddonDirType::Loading, false);
        for a in [&a1, &a2, &a3] {
            db.upsert_addon(a).unwrap();
        }

        let parent = save_folder(
            &db,
            SaveFolderRequest {
                id: None,
                parent_id: None,
                name: "Survivor Pack".into(),
                mode: FolderMode::Single,
                color: None,
                note: "".into(),
                sort_order: Some(0),
            },
        )
        .unwrap();
        let pack_a = save_folder(
            &db,
            SaveFolderRequest {
                id: None,
                parent_id: Some(parent.id.clone()),
                name: "Pack A".into(),
                mode: FolderMode::Normal,
                color: None,
                note: "".into(),
                sort_order: Some(0),
            },
        )
        .unwrap();
        let pack_b = save_folder(
            &db,
            SaveFolderRequest {
                id: None,
                parent_id: Some(parent.id.clone()),
                name: "Pack B".into(),
                mode: FolderMode::Lockstep,
                color: None,
                note: "".into(),
                sort_order: Some(1),
            },
        )
        .unwrap();
        set_folder_addons(&db, &pack_a.id, std::slice::from_ref(&a1.id)).unwrap();
        set_folder_addons(&db, &pack_b.id, &[a2.id.clone(), a3.id.clone()]).unwrap();

        // Enabling `a2` inside Lockstep child `pack_b` enables BOTH `a2` and `a3`,
        // AND disables sibling `a1` because ancestor `parent` is Single!
        let plan =
            plan_toggle_addons_in_folder(&db, &pack_b.id, std::slice::from_ref(&a2.id), true)
                .unwrap();
        assert_eq!(plan.to_enable, vec![a2.id.clone(), a3.id.clone()]);
        assert_eq!(plan.to_disable, vec![a1.id.clone()]);
    }

    #[test]
    fn import_collection_to_folder_pulls_full_bundles_and_reuses_existing_folder() {
        let (_tmp, db) = setup_db();
        let p1 = make_addon(501, AddonDirType::Loading, true);
        let p2 = make_addon(502, AddonDirType::Loading, true);
        db.upsert_addon(&p1).unwrap();
        db.upsert_addon(&p2).unwrap();

        db.save_bundle(&BundleRecord {
            id: BundleId::new("bundle:501").unwrap(),
            name: "Campaign 501".into(),
            kind: BundleKind::CampaignParts,
            locked: false,
            member_addon_ids: vec![p1.id.clone(), p2.id.clone()],
            maps: vec![],
            cover_image: None,
        })
        .unwrap();

        // Tracked collection only lists Part 1 (`501`), yet Part 2 (`502`) is bundled with it!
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
        assert_eq!(imported.name, "Coop Favorites");
        assert!(imported.addon_ids.contains(&p1.id));
        assert!(imported.addon_ids.contains(&p2.id));

        // Importing a second time reuses the same folder instead of duplicating it
        let reimported = import_collection_to_folder(&db, col_id, None).unwrap();
        assert_eq!(reimported.id, imported.id);
        assert_eq!(db.list_folders().unwrap().len(), 1);
    }
}
