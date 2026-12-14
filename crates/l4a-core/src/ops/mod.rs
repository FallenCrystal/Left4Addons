mod mutations;
mod naming;
mod rename;
#[cfg(test)]
mod tests;

pub use l4a_protocol::L4D2_MAX_ADDON_PATH_BYTES;
pub(crate) use mutations::{delete_addons_checked, move_addons_checked, toggle_addons_checked};
pub use naming::{
    build_target_vpk_name, build_target_vpk_name_in_dir, measure_path_bytes,
    normalize_rename_rules, sanitize_vpk_filename, sanitize_vpk_filename_in_dir,
    validate_rename_rules,
};
pub(crate) use rename::apply_renames_checked;
pub use rename::preview_batch_rename;

use crate::db::LocalDb;
use crate::error::CoreError;
use crate::file_changes::{occupied, FileChanges};
use l4a_protocol::{
    AddonBatchReport, AddonDirType, AddonId, AddonOperationOutcome, AddonOperationResult,
    AddonSummary, AppConfig,
};
use l4a_vpk::{inspect_dummy_vpk, DummyInspection};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn append_os_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os: OsString = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

pub(crate) fn strip_suffix_ascii_case<'a>(input: &'a str, suffix: &str) -> Option<&'a str> {
    let start = input.len().checked_sub(suffix.len())?;
    input
        .get(start..)?
        .eq_ignore_ascii_case(suffix)
        .then(|| &input[..start])
}

pub(crate) fn strip_vpk_stem(raw: &str) -> &str {
    let s = strip_suffix_ascii_case(raw, ".disabled").unwrap_or(raw);
    strip_suffix_ascii_case(s, ".vpk").unwrap_or(s)
}

pub(crate) fn strip_leading_bracket_prefixes(raw: &str) -> &str {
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

pub(super) fn addons_by_id(db: &LocalDb) -> Result<HashMap<AddonId, AddonSummary>, CoreError> {
    Ok(db
        .list_addons()?
        .into_iter()
        .map(|addon| (addon.id.clone(), addon))
        .collect())
}

pub(super) fn find_addon<'a>(
    addons: &'a HashMap<AddonId, AddonSummary>,
    id: &AddonId,
) -> Result<&'a AddonSummary, CoreError> {
    addons
        .get(id)
        .ok_or_else(|| CoreError::NotFound(format!("未找到模组: {id}")))
}

pub(crate) fn addon_path<'a>(
    config: &AppConfig,
    addon: &'a AddonSummary,
) -> Result<&'a Path, CoreError> {
    let path = addon
        .current_path
        .as_deref()
        .map(Path::new)
        .ok_or_else(|| CoreError::InvalidInput(format!("模组未安装: {}", addon.id)))?;
    let directory = match addon.primary_dir {
        Some(AddonDirType::Loading) => &config.loading_dir,
        Some(AddonDirType::Workshop) => &config.workshop_dir,
        None => return Err(CoreError::Conflict("模组目录已变化，请重新扫描".into())),
    };
    if directory.is_empty() || path.parent() != Some(Path::new(directory)) {
        return Err(CoreError::Conflict("模组目录已变化，请重新扫描".into()));
    }
    Ok(path)
}

pub(crate) fn take_addon_file(
    changes: &mut FileChanges,
    addon: &AddonSummary,
    source: &Path,
) -> Result<(PathBuf, String), CoreError> {
    let backup = changes.take(source)?;
    match inspect_dummy_vpk(&backup) {
        DummyInspection::RealVpk {
            content_hash,
            file_size,
            ..
        } if addon.content_hash.as_ref() == Some(&content_hash) && addon.file_size == file_size => {
            Ok((backup, content_hash))
        }
        _ => Err(CoreError::Conflict(format!(
            "源文件已变化，请重新扫描: {}",
            source.display()
        ))),
    }
}

pub(super) fn dir_vpk_chunk_stem(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let base = strip_suffix_ascii_case(name, ".disabled").unwrap_or(name);
    strip_suffix_ascii_case(base, "_dir.vpk").map(str::to_string)
}

pub(super) fn companion_dir_chunks(
    dir_vpk_path: &Path,
) -> Result<Vec<(String, PathBuf)>, CoreError> {
    let Some(stem) = dir_vpk_chunk_stem(dir_vpk_path) else {
        return Ok(Vec::new());
    };
    let Some(parent) = dir_vpk_path.parent() else {
        return Ok(Vec::new());
    };
    if !parent.is_dir() {
        return Ok(Vec::new());
    }
    let stem_lower = format!("{}_", stem.to_ascii_lowercase());
    let mut chunks = Vec::new();
    for entry in fs::read_dir(parent)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let Some(rest) = lower.strip_prefix(&stem_lower) else {
            continue;
        };
        let Some(digits) = rest.strip_suffix(".vpk") else {
            continue;
        };
        if digits.len() == 3 && digits.bytes().all(|b| b.is_ascii_digit()) {
            chunks.push((digits.to_string(), path));
        }
    }
    chunks.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(chunks)
}

pub(super) fn map_companion_chunks(
    companions: Vec<(String, PathBuf)>,
    target: &Path,
) -> Option<Vec<(PathBuf, PathBuf)>> {
    if companions.is_empty() {
        return Some(Vec::new());
    }
    let target_dir = target.parent()?;
    let stem = dir_vpk_chunk_stem(target)?;
    Some(
        companions
            .into_iter()
            .map(|(idx, src)| (src, target_dir.join(format!("{stem}_{idx}.vpk"))))
            .collect(),
    )
}

pub(super) fn require_free(path: &Path) -> Result<(), CoreError> {
    if occupied(path)? {
        return Err(target_conflict(path));
    }
    Ok(())
}

pub(super) fn target_conflict(path: &Path) -> CoreError {
    CoreError::Conflict(format!("目标文件已存在或重复: {}", path.display()))
}

pub(super) fn run_batch<'a, T>(
    inputs: impl IntoIterator<Item = (&'a AddonId, T)>,
    mut apply: impl FnMut(&AddonId, T) -> Result<bool, CoreError>,
) -> Vec<AddonOperationResult> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut failed = false;
    for (id, input) in inputs {
        if !seen.insert(id) {
            continue;
        }
        let outcome = if failed {
            AddonOperationOutcome::NotAttempted
        } else {
            match apply(id, input) {
                Ok(true) => AddonOperationOutcome::Applied,
                Ok(false) => AddonOperationOutcome::Unchanged,
                Err(error) => {
                    failed = true;
                    AddonOperationOutcome::Failed {
                        error: error.into(),
                    }
                }
            }
        };
        items.push(AddonOperationResult {
            addon_id: id.clone(),
            outcome,
        });
    }
    items
}

pub(super) fn refresh_batch<T>(
    items: Vec<AddonOperationResult>,
    refresh: impl FnOnce() -> Result<T, CoreError>,
) -> AddonBatchReport {
    let refresh_error = if items.is_empty() {
        None
    } else {
        refresh().err().map(Into::into)
    };
    AddonBatchReport {
        items,
        refresh_error,
    }
}

pub fn search_by_map_code(db: &LocalDb, query: &str) -> Result<Vec<AddonSummary>, CoreError> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    let addons = db.list_addons()?;
    Ok(addons
        .into_iter()
        .filter(|a| {
            a.maps.iter().any(|m| {
                m.code.to_ascii_lowercase().contains(&needle)
                    || m.name.to_ascii_lowercase().contains(&needle)
            })
        })
        .collect())
}
