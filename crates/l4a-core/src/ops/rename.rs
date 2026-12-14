use super::mutations::publish_addon_path_with_chunks;
use super::naming::{build_target_vpk_name_in_dir, sanitize_vpk_filename_with_options};
use super::{
    addon_path, addons_by_id, append_os_suffix, companion_dir_chunks, dir_vpk_chunk_stem,
    find_addon, refresh_batch, require_free, run_batch, target_conflict,
};
use crate::db::LocalDb;
use crate::error::CoreError;
use crate::file_changes::{occupied, regular_file, same_file};
use crate::scanner::scan_and_commit;
use l4a_protocol::{
    AddonBatchReport, AddonDirType, AddonId, AddonOperationOutcome, AddonOperationResult,
    AddonSummary, AppConfig, InstallState, RenamePreviewItem, RenameRuleConfig,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub fn preview_batch_rename(
    db: &LocalDb,
    config: &AppConfig,
    rules: &RenameRuleConfig,
    addon_ids: &[AddonId],
) -> Result<Vec<RenamePreviewItem>, CoreError> {
    let addons = db.list_addons()?;
    let folders = db.list_folders()?;
    let mut folder_name_by_addon: HashMap<AddonId, String> = HashMap::new();
    for f in folders {
        for aid in f.addon_ids {
            folder_name_by_addon
                .entry(aid)
                .or_insert_with(|| f.name.clone());
        }
    }

    let target_set: HashSet<&AddonId> = addon_ids.iter().collect();
    let mut seen_targets = HashSet::new();
    let mut items = Vec::new();
    let loading_dir =
        (!config.loading_dir.trim().is_empty()).then(|| Path::new(&config.loading_dir));

    for addon in addons {
        if !target_set.is_empty() && !target_set.contains(&addon.id) {
            continue;
        }
        if addon.install_state != InstallState::Installed {
            continue;
        }
        let Some(ref cur_name) = addon.current_file_name else {
            continue;
        };
        let group_prefix = folder_name_by_addon.get(&addon.id).map(String::as_str);
        let preferred_meta_title = match config.addon_name_preference {
            l4a_protocol::AddonNamePreference::AddonTitle => addon
                .addon_title
                .as_deref()
                .or(addon.workshop_title.as_deref()),
            l4a_protocol::AddonNamePreference::WorkshopTitle
            | l4a_protocol::AddonNamePreference::FileName => addon
                .workshop_title
                .as_deref()
                .or(addon.addon_title.as_deref()),
        };
        let base_title =
            preferred_meta_title.unwrap_or_else(|| strip_leading_bracket_prefixes(&addon.title));
        let target_vpk = build_target_vpk_name_in_dir(
            addon.workshop_id,
            group_prefix,
            base_title,
            rules,
            loading_dir,
        );
        let conflict = plan_rename(config, &addon, &target_vpk, &mut seen_targets)
            .err()
            .map(|error| error.to_string());

        items.push(RenamePreviewItem {
            addon_id: addon.id,
            current_file_name: cur_name.clone(),
            target_file_name: target_vpk,
            conflict,
        });
    }

    Ok(items)
}

fn strip_leading_bracket_prefixes(raw: &str) -> &str {
    let mut rest = raw.trim();
    while let Some(after_open) = rest.strip_prefix('[') {
        if let Some((_, tail)) = after_open.split_once(']') {
            let trimmed_tail = tail.trim();
            if !trimmed_tail.is_empty() {
                rest = trimmed_tail;
                continue;
            }
        }
        break;
    }
    rest
}

struct RenamePlan<'a> {
    addon: &'a AddonSummary,
    source: &'a Path,
    target: PathBuf,
    sibling: PathBuf,
    vpk_name: String,
}

fn plan_rename<'a>(
    config: &AppConfig,
    addon: &'a AddonSummary,
    vpk_name: &str,
    reserved: &mut HashSet<String>,
) -> Result<Option<RenamePlan<'a>>, CoreError> {
    if addon.primary_dir == Some(AddonDirType::Workshop) {
        return Err(CoreError::Conflict(format!(
            "模组 {} 位于 workshop/ 目录，禁止直接重命名，请先移至 loading/",
            addon.id
        )));
    }
    let source = addon_path(config, addon)?;
    let parent = source
        .parent()
        .ok_or_else(|| CoreError::InvalidInput("无效源目录".into()))?;
    let enabled_path = parent.join(vpk_name);
    let disabled_path = append_os_suffix(&enabled_path, ".disabled");
    let target_key = enabled_path.to_string_lossy().to_ascii_lowercase();
    let (target, sibling) = if addon.enabled {
        (enabled_path, disabled_path)
    } else {
        (disabled_path, enabled_path)
    };
    if source == target {
        return Ok(None);
    }
    let case_only = source
        .to_string_lossy()
        .eq_ignore_ascii_case(&target.to_string_lossy());
    if occupied(&target)?
        && !(case_only && same_file(&regular_file(source)?, &regular_file(&target)?))
    {
        return Err(target_conflict(&target));
    }
    require_free(&sibling)?;
    if !reserved.insert(target_key) {
        return Err(target_conflict(&target));
    }
    Ok(Some(RenamePlan {
        addon,
        source,
        target,
        sibling,
        vpk_name: vpk_name.to_string(),
    }))
}

pub fn apply_renames(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    renames: &[(AddonId, String)],
) -> Result<AddonBatchReport, CoreError> {
    apply_renames_checked(db, config, image_cache_dir, renames, |_| Ok(()))
}

pub(crate) fn apply_renames_checked(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    renames: &[(AddonId, String)],
    mut check: impl FnMut(&AddonId) -> Result<(), CoreError>,
) -> Result<AddonBatchReport, CoreError> {
    let mut ids = HashSet::new();
    if renames.iter().any(|(id, _)| !ids.insert(id)) {
        return Err(CoreError::InvalidInput("批量重命名包含重复模组 ID".into()));
    }
    let addons = addons_by_id(db)?;
    let mut plans = Vec::with_capacity(renames.len());
    let mut reserved_dests = HashSet::new();
    for (id, raw_name) in renames {
        let plan_result = find_addon(&addons, id).and_then(|addon| {
            let source = addon_path(config, addon)?;
            let companions = companion_dir_chunks(source)?;
            let vpk_name = sanitize_vpk_filename_with_options(
                raw_name,
                &config.rename_rules,
                source.parent(),
                !companions.is_empty(),
            );
            let plan = plan_rename(config, addon, &vpk_name, &mut reserved_dests)?;
            Ok(plan.map(|p| (p, companions)))
        });
        match plan_result {
            Ok(plan) => plans.push((id, plan)),
            Err(error) => {
                let failure = AddonOperationOutcome::Failed {
                    error: error.into(),
                };
                let items = renames
                    .iter()
                    .map(|(addon_id, _)| AddonOperationResult {
                        addon_id: addon_id.clone(),
                        outcome: if addon_id == id {
                            failure.clone()
                        } else {
                            AddonOperationOutcome::NotAttempted
                        },
                    })
                    .collect();
                return Ok(AddonBatchReport {
                    items,
                    refresh_error: None,
                });
            }
        }
    }

    let mut renamed = Vec::new();
    let items = run_batch(plans, |id, entry| {
        let Some((plan, companions)) = entry else {
            return Ok(false);
        };
        check(id)?;
        let companion_pairs = if !companions.is_empty() {
            let target_dir = plan
                .target
                .parent()
                .ok_or_else(|| CoreError::InvalidInput("无效目标目录".into()))?;
            let stem = dir_vpk_chunk_stem(&plan.target).ok_or_else(|| {
                CoreError::InvalidInput("多卷目录包仅支持重命名为 *_dir.vpk".into())
            })?;
            companions
                .into_iter()
                .map(|(idx_suffix, chunk_src)| {
                    let chunk_dst = target_dir.join(format!("{stem}_{idx_suffix}.vpk"));
                    (chunk_src, chunk_dst)
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut updated = plan.addon.clone();
        updated.current_file_name = Some(plan.vpk_name);
        updated.current_path = Some(plan.target.to_string_lossy().into_owned());
        publish_addon_path_with_chunks(
            db,
            &updated,
            plan.source,
            &plan.target,
            Some(&plan.sibling),
            &companion_pairs,
        )?;
        renamed.push(updated);
        Ok(true)
    });
    Ok(refresh_batch(items, || {
        scan_and_commit(db, config, image_cache_dir, renamed, |_, _| Ok(()))
    }))
}
