use super::{
    addon_path, addons_by_id, append_os_suffix, companion_dir_chunks, dir_vpk_chunk_stem,
    find_addon, refresh_batch, require_free, run_batch, strip_suffix_ascii_case, take_addon_file,
};
use crate::db::LocalDb;
use crate::error::CoreError;
use crate::file_changes::{occupied, take_matching_dummy, FileChanges};
use crate::scanner::{scan_and_commit, scan_workspace};
use l4a_protocol::{
    AddonBatchReport, AddonDirType, AddonId, AddonSummary, AppConfig, InstallState, IssueId,
};
use l4a_vpk::{inspect_dummy_vpk, DummyInspection, DummySpec};
use std::fs;
use std::path::{Path, PathBuf};

pub fn move_addons(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    addon_ids: &[AddonId],
    target_dir_type: AddonDirType,
) -> Result<AddonBatchReport, CoreError> {
    move_addons_checked(
        db,
        config,
        image_cache_dir,
        addon_ids,
        target_dir_type,
        |_| Ok(()),
    )
}

pub(crate) fn move_addons_checked(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    addon_ids: &[AddonId],
    target_dir_type: AddonDirType,
    mut check: impl FnMut(&AddonId) -> Result<(), CoreError>,
) -> Result<AddonBatchReport, CoreError> {
    if addon_ids.is_empty() {
        return Ok(AddonBatchReport {
            items: Vec::new(),
            refresh_error: None,
        });
    }
    let target_dir = match target_dir_type {
        AddonDirType::Loading => Path::new(&config.loading_dir),
        AddonDirType::Workshop => Path::new(&config.workshop_dir),
    };
    if target_dir.as_os_str().is_empty() {
        return Err(CoreError::InvalidInput("目标模组目录未配置".into()));
    }
    fs::create_dir_all(target_dir)?;

    let addons = addons_by_id(db)?;
    let mut moved = Vec::new();
    let items = run_batch(addon_ids.iter().map(|id| (id, ())), |id, ()| {
        let addon = find_addon(&addons, id)?;
        let src = addon_path(config, addon)?;
        if addon.primary_dir == Some(target_dir_type) {
            return Ok(false);
        }
        let orig_name = src
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| CoreError::InvalidInput("无效源文件名".into()))?;

        let (dst, sibling, next_enabled, next_vpk_name) = match target_dir_type {
            AddonDirType::Workshop => {
                let target_vpk = match addon.workshop_id {
                    Some(wid) => format!("{wid}.vpk"),
                    None => strip_suffix_ascii_case(orig_name, ".disabled")
                        .unwrap_or(orig_name)
                        .to_string(),
                };
                let dst = target_dir.join(&target_vpk);
                let disabled_sibling = append_os_suffix(&dst, ".disabled");
                (dst, disabled_sibling, true, target_vpk)
            }
            AddonDirType::Loading => {
                let dst = target_dir.join(orig_name);
                let clean_vpk = strip_suffix_ascii_case(orig_name, ".disabled")
                    .unwrap_or(orig_name)
                    .to_string();
                let sibling = if addon.enabled {
                    append_os_suffix(&dst, ".disabled")
                } else {
                    target_dir.join(&clean_vpk)
                };
                (dst, sibling, addon.enabled, clean_vpk)
            }
        };

        require_free(&sibling)?;
        let source_dir = src
            .parent()
            .ok_or_else(|| CoreError::InvalidInput("无效源目录".into()))?;
        if fs::canonicalize(source_dir)? == fs::canonicalize(target_dir)? {
            return Err(CoreError::Conflict("源目录与目标目录冲突或已变化".into()));
        }

        check(id)?;
        let updated = FileChanges::run(|changes| {
            let chunk_pairs = if target_dir_type == AddonDirType::Loading
                || target_dir_type == AddonDirType::Workshop
            {
                let chunks = companion_dir_chunks(src)?;
                if !chunks.is_empty() {
                    let dst_stem = dir_vpk_chunk_stem(&dst);
                    if let Some(stem) = dst_stem {
                        let mut out = Vec::with_capacity(chunks.len());
                        for (idx_suffix, chunk_src) in chunks {
                            let chunk_dst = target_dir.join(format!("{stem}_{idx_suffix}.vpk"));
                            require_free(&chunk_dst)?;
                            out.push((changes.take(&chunk_src)?, chunk_dst));
                        }
                        out
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            if occupied(&dst)? {
                let wid = addon
                    .workshop_id
                    .filter(|_| target_dir_type == AddonDirType::Workshop)
                    .ok_or_else(|| {
                        CoreError::Conflict(format!("目标文件已存在: {}", dst.display()))
                    })?;
                take_matching_dummy(changes, &dst, wid)?;
            }
            let (backup, content_hash) = take_addon_file(changes, addon, src)?;
            changes.publish_copy(&backup, &dst)?;
            for (chunk_backup, chunk_dst) in chunk_pairs {
                changes.publish_copy(&chunk_backup, &chunk_dst)?;
            }

            let mut has_dummy = false;
            if let Some(wid) = addon
                .workshop_id
                .filter(|_| target_dir_type == AddonDirType::Loading && config.enable_dummy_bypass)
            {
                if config.workshop_dir.trim().is_empty() {
                    return Err(CoreError::InvalidInput(
                        "已启用 Dummy Bypass，但未配置 workshop_dir".into(),
                    ));
                }
                let dummy_path = Path::new(&config.workshop_dir).join(format!("{wid}.vpk"));
                take_matching_dummy(changes, &dummy_path, wid)?;
                changes.publish_dummy(
                    &dst,
                    &dummy_path,
                    &DummySpec {
                        workshop_id: wid,
                        original_hash: content_hash,
                        original_size: addon.file_size,
                        original_time_updated: addon.remote_time_updated,
                    },
                )?;
                has_dummy = true;
            }

            let mut updated = addon.clone();
            updated.primary_dir = Some(target_dir_type);
            updated.enabled = next_enabled;
            updated.current_file_name = Some(next_vpk_name);
            updated.current_path = Some(dst.to_string_lossy().into_owned());
            updated.has_dummy_bypass = has_dummy;
            changes.verify()?;
            require_free(&sibling)?;
            db.update_addon_file_state(&updated)?;
            Ok(updated)
        })?;
        moved.push(updated);
        Ok(true)
    });

    let moved_to_workshop: Vec<_> = moved
        .iter()
        .filter(|addon| addon.primary_dir == Some(AddonDirType::Workshop))
        .filter_map(|addon| addon.workshop_id)
        .collect();
    Ok(refresh_batch(items, || {
        scan_and_commit(db, config, image_cache_dir, moved, |tx, _| {
            for wid in moved_to_workshop {
                LocalDb::mark_issue_resolved_tx(tx, &IssueId(format!("new_ws_{wid}")))?;
            }
            Ok(())
        })
    }))
}

pub fn toggle_addons<'a>(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    toggles: impl IntoIterator<Item = (&'a AddonId, bool)>,
    allow_workshop_dir: bool,
) -> Result<AddonBatchReport, CoreError> {
    toggle_addons_checked(
        db,
        config,
        image_cache_dir,
        toggles,
        allow_workshop_dir,
        |_| Ok(()),
    )
}

pub(crate) fn toggle_addons_checked<'a>(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    toggles: impl IntoIterator<Item = (&'a AddonId, bool)>,
    allow_workshop_dir: bool,
    mut check: impl FnMut(&AddonId) -> Result<(), CoreError>,
) -> Result<AddonBatchReport, CoreError> {
    let addons = addons_by_id(db)?;
    let mut changed = Vec::new();
    let items = run_batch(toggles, |id, enabled| {
        let addon = find_addon(&addons, id)?;
        if addon.enabled == enabled {
            return Ok(false);
        }
        if addon.primary_dir == Some(AddonDirType::Workshop) && !allow_workshop_dir {
            return Err(CoreError::Conflict(format!(
                "模组 {id} 位于 workshop/ 目录，禁止直接切换启用状态，请先移至 loading/"
            )));
        }
        let src = addon_path(config, addon)?;
        let name = src
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| CoreError::InvalidInput("无效源文件名".into()))?;
        let dst = if enabled {
            let enabled_name = strip_suffix_ascii_case(name, ".disabled")
                .ok_or_else(|| CoreError::Conflict("文件启用状态已变化，请重新扫描".into()))?;
            src.with_file_name(enabled_name)
        } else {
            append_os_suffix(src, ".disabled")
        };
        require_free(&dst)?;
        check(id)?;
        let mut updated = addon.clone();
        updated.enabled = enabled;
        updated.current_path = Some(dst.to_string_lossy().into_owned());
        publish_addon_path(db, &updated, src, &dst, None)?;
        changed.push(updated);
        Ok(true)
    });

    Ok(refresh_batch(items, || {
        scan_and_commit(db, config, image_cache_dir, changed, |_, _| Ok(()))
    }))
}

pub fn delete_addons(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    addon_ids: &[AddonId],
    delete_disk_file: bool,
    purge_known_record: bool,
) -> Result<AddonBatchReport, CoreError> {
    delete_addons_checked(
        db,
        config,
        image_cache_dir,
        addon_ids,
        delete_disk_file,
        purge_known_record,
        |_| Ok(()),
    )
}

pub(crate) fn delete_addons_checked(
    db: &LocalDb,
    config: &AppConfig,
    image_cache_dir: &Path,
    addon_ids: &[AddonId],
    delete_disk_file: bool,
    purge_known_record: bool,
    mut check: impl FnMut(&AddonId) -> Result<(), CoreError>,
) -> Result<AddonBatchReport, CoreError> {
    let addons = addons_by_id(db)?;
    let items = run_batch(addon_ids.iter().map(|id| (id, ())), |id, ()| {
        let Some(addon) = addons.get(id) else {
            return Ok(false);
        };
        if purge_known_record && !delete_disk_file && addon.install_state == InstallState::Installed
        {
            return Err(CoreError::Conflict(format!("模组 {id} 仍处于安装状态")));
        }
        if delete_disk_file {
            check(id)?;
        }
        FileChanges::run(|changes| {
            let mut removed_file = false;
            if delete_disk_file {
                if addon.current_path.is_some() {
                    let path = addon_path(config, addon)?;
                    if occupied(path)? {
                        take_addon_file(changes, addon, path)?;
                        removed_file = true;
                    }
                    for (_, chunk_path) in companion_dir_chunks(path)? {
                        if occupied(&chunk_path)? {
                            changes.take(&chunk_path)?;
                            removed_file = true;
                        }
                    }
                }
                if let Some(wid) = addon
                    .workshop_id
                    .filter(|_| !config.workshop_dir.is_empty())
                {
                    let dummy_path = Path::new(&config.workshop_dir).join(format!("{wid}.vpk"));
                    if occupied(&dummy_path)?
                        && matches!(inspect_dummy_vpk(&dummy_path), DummyInspection::Dummy(_))
                    {
                        take_matching_dummy(changes, &dummy_path, wid)?;
                        removed_file = true;
                    }
                }
            }
            changes.verify()?;
            if purge_known_record {
                db.delete_addon_record(id)?;
            } else if delete_disk_file && addon.install_state != InstallState::UninstalledKnown {
                db.mark_addon_uninstalled(id)?;
            } else {
                return Ok(removed_file);
            }
            Ok(true)
        })
    });
    Ok(refresh_batch(items, || {
        scan_workspace(db, config, image_cache_dir)
    }))
}

fn publish_addon_path(
    db: &LocalDb,
    addon: &AddonSummary,
    source: &Path,
    target: &Path,
    sibling: Option<&Path>,
) -> Result<(), CoreError> {
    publish_addon_path_with_chunks(db, addon, source, target, sibling, &[])
}

pub(super) fn publish_addon_path_with_chunks(
    db: &LocalDb,
    addon: &AddonSummary,
    source: &Path,
    target: &Path,
    sibling: Option<&Path>,
    companion_targets: &[(PathBuf, PathBuf)],
) -> Result<(), CoreError> {
    FileChanges::run(|changes| {
        let (backup, _) = take_addon_file(changes, addon, source)?;
        let mut taken_chunks = Vec::with_capacity(companion_targets.len());
        for (chunk_src, chunk_dst) in companion_targets {
            taken_chunks.push((changes.take(chunk_src)?, chunk_dst));
        }
        changes.publish_copy(&backup, target)?;
        for (chunk_backup, chunk_dst) in taken_chunks {
            require_free(chunk_dst)?;
            changes.publish_copy(&chunk_backup, chunk_dst)?;
        }
        changes.verify()?;
        if let Some(sibling) = sibling {
            require_free(sibling)?;
        }
        db.update_addon_file_state(addon)
    })
}
