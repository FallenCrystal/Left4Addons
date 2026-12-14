mod context;
mod planner;

use crate::db::LocalDb;
use crate::error::CoreError;
use crate::ops::toggle_addons_checked;
use context::FolderContext;
use l4a_protocol::{
    AddonDirType, AddonId, AddonOperationOutcome, AppConfig, FolderId, FolderMode,
    FolderToggleReport,
};
use planner::SubtreeSelectOpts;
use std::collections::{HashMap, HashSet};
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
    pub(super) fn without_enable(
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

    pub(super) fn skipped_only(folder_id: &FolderId, skipped: Vec<AddonId>) -> Self {
        Self::without_enable(folder_id, Vec::new(), skipped, Vec::new())
    }
}

pub(super) fn dedup_preserve(items: Vec<AddonId>) -> Vec<AddonId> {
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
