use crate::db::repo::{expand_bundle_siblings, pick_majority_folder, AddonToggleState};
use crate::db::LocalDb;
use crate::error::CoreError;
use l4a_protocol::{
    AddonDirType, AddonFolder, AddonId, BundleRecord, FolderId, FolderMode, InstallState,
};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Debug, Clone)]
pub(super) enum LogicalEntry {
    Addon(AddonId),
    Bundle(Vec<AddonId>),
    Subfolder {
        folder_id: FolderId,
        loading_ids: Vec<AddonId>,
    },
}

impl LogicalEntry {
    pub(super) fn loading_ids(&self) -> &[AddonId] {
        match self {
            LogicalEntry::Addon(id) => std::slice::from_ref(id),
            LogicalEntry::Bundle(ids) => ids,
            LogicalEntry::Subfolder { loading_ids, .. } => loading_ids,
        }
    }
}

pub(super) struct FolderContext {
    pub(super) folder_order: Vec<FolderId>,
    pub(super) folders_by_id: HashMap<FolderId, AddonFolder>,
    pub(super) remembered_by_folder: HashMap<FolderId, Vec<AddonId>>,
    pub(super) children_by_parent: HashMap<Option<FolderId>, Vec<FolderId>>,
    pub(super) addon_folder: HashMap<AddonId, FolderId>,
    pub(super) addons_by_id: HashMap<AddonId, AddonToggleState>,
    bundles: Vec<BundleRecord>,
}

impl FolderContext {
    pub(super) fn load(db: &LocalDb) -> Result<Self, CoreError> {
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

    pub(super) fn require_folder(&self, id: &FolderId) -> Result<&AddonFolder, CoreError> {
        self.folders_by_id
            .get(id)
            .ok_or_else(|| CoreError::NotFound(format!("文件夹不存在: {id}")))
    }

    pub(super) fn direct_loading_ids(&self, folder: &AddonFolder) -> Vec<AddonId> {
        folder
            .addon_ids
            .iter()
            .filter(|id| self.is_in_dir(id, AddonDirType::Loading))
            .cloned()
            .collect()
    }

    pub(super) fn is_in_dir(&self, id: &AddonId, dir: AddonDirType) -> bool {
        self.addons_by_id
            .get(id)
            .is_some_and(|(state, d, _)| *state == InstallState::Installed && *d == Some(dir))
    }

    pub(super) fn is_enabled(&self, id: &AddonId) -> bool {
        self.addons_by_id
            .get(id)
            .is_some_and(|(state, _, en)| *state == InstallState::Installed && *en)
    }

    pub(super) fn is_single_mode(&self, id: &FolderId) -> bool {
        self.folders_by_id
            .get(id)
            .is_some_and(|f| matches!(f.mode, FolderMode::Single | FolderMode::SingleRandom))
    }

    pub(super) fn subtree_folder_ids(&self, root_id: &FolderId) -> Vec<FolderId> {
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

    pub(super) fn subtree_addon_ids(&self, root_id: &FolderId) -> Vec<AddonId> {
        self.subtree_folder_ids(root_id)
            .into_iter()
            .filter_map(|fid| self.folders_by_id.get(&fid))
            .flat_map(|f| f.addon_ids.iter().cloned())
            .collect()
    }

    pub(super) fn subtree_ids_in_dir(&self, root_id: &FolderId, dir: AddonDirType) -> Vec<AddonId> {
        let mut seen = HashSet::new();
        self.subtree_addon_ids(root_id)
            .into_iter()
            .filter(|aid| self.is_in_dir(aid, dir) && seen.insert(aid.clone()))
            .collect()
    }

    pub(super) fn enabled_subtree_ids_in_dir(
        &self,
        root_id: &FolderId,
        dir: AddonDirType,
    ) -> Vec<AddonId> {
        self.subtree_ids_in_dir(root_id, dir)
            .into_iter()
            .filter(|id| self.is_enabled(id))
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

    pub(super) fn expand_cohesive_bundle_targets(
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

    pub(super) fn logical_entries(&self, folder_id: &FolderId) -> Vec<LogicalEntry> {
        let Some(folder) = self.folders_by_id.get(folder_id) else {
            return Vec::new();
        };
        let direct_loading = self.direct_loading_ids(folder);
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

    pub(super) fn ancestors_with_child(&self, folder_id: &FolderId) -> Vec<(FolderId, FolderId)> {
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

    pub(super) fn outer_lockstep(&self, folder_id: &FolderId) -> Option<FolderId> {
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

    pub(super) fn pin_single_ancestors(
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
}
