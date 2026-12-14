use super::ACTIVE_CUSTOM_MAP_UNLOAD;
use crate::error::CoreError;
use crate::game::{normalize_lock_vpk_path, DiscoveredGameProcess, StartupLockedSet};
use crate::ops::addon_path;
use l4a_protocol::{
    normalize_win_vpk_path, strip_win_dir_prefix, win_vpk_paths_eq, AddonId, AddonSummary,
    AppConfig, FileRole, InstallState,
};
use l4a_vpk::{inspect_vpk_mount_scope, is_official_valve_map, vpk_backs_active_custom_map};
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub(super) fn paths_eq(a: &str, b: &str) -> bool {
    win_vpk_paths_eq(a, b)
}

/// Pre-resolved NTFS junction / symlink equivalence between a configured directory
/// (`cfg.loading_dir` / `cfg.workshop_dir`) and L4D2's `<mod_dir>\addons`.
pub(super) struct EnginePathAliasResolver {
    engine_addons: String,
    engine_workshop: String,
    norm_loading: String,
    norm_workshop: String,
    loading_junctioned: bool,
    workshop_junctioned: bool,
}

impl EnginePathAliasResolver {
    pub(super) fn new(cfg: &AppConfig, mod_dir: &str) -> Self {
        let norm_mod = normalize_win_vpk_path(mod_dir);
        if norm_mod.is_empty() {
            return Self {
                engine_addons: String::new(),
                engine_workshop: String::new(),
                norm_loading: String::new(),
                norm_workshop: String::new(),
                loading_junctioned: false,
                workshop_junctioned: false,
            };
        }
        let engine_addons = format!(r"{norm_mod}\addons");
        let engine_workshop = format!(r"{engine_addons}\workshop");
        let norm_loading = normalize_win_vpk_path(&cfg.loading_dir);
        let norm_workshop = normalize_win_vpk_path(&cfg.workshop_dir);

        let same_canon = |raw_a: &Path, raw_b: &Path, norm_a: &str, norm_b: &str| -> bool {
            if norm_a.is_empty() || norm_b.is_empty() || norm_a.eq_ignore_ascii_case(norm_b) {
                return false;
            }
            match (std::fs::canonicalize(raw_a), std::fs::canonicalize(raw_b)) {
                (Ok(ca), Ok(cb)) => ca == cb,
                _ => false,
            }
        };
        let mod_path = Path::new(mod_dir.trim());
        let loading_junctioned = same_canon(
            Path::new(cfg.loading_dir.trim()),
            &mod_path.join("addons"),
            &norm_loading,
            &engine_addons,
        );
        let workshop_junctioned = same_canon(
            Path::new(cfg.workshop_dir.trim()),
            &mod_path.join("addons").join("workshop"),
            &norm_workshop,
            &engine_workshop,
        );
        Self {
            engine_addons,
            engine_workshop,
            norm_loading,
            norm_workshop,
            loading_junctioned,
            workshop_junctioned,
        }
    }

    pub(super) fn expand_slice(&self, paths: &[String]) -> Vec<String> {
        if paths.is_empty() {
            return Vec::new();
        }
        if !self.loading_junctioned && !self.workshop_junctioned {
            return paths.to_vec();
        }
        let mut out = Vec::with_capacity(paths.len() * 2);
        for p in paths {
            self.push_aliases(p, &mut out);
        }
        out
    }

    pub(super) fn expand_one(&self, path: &str) -> Vec<String> {
        let mut out = Vec::with_capacity(if self.loading_junctioned || self.workshop_junctioned {
            2
        } else {
            1
        });
        self.push_aliases(path, &mut out);
        out
    }

    fn push_aliases(&self, p: &str, out: &mut Vec<String>) {
        push_unique_path(out, p.to_string());
        if !self.loading_junctioned && !self.workshop_junctioned {
            return;
        }
        let norm_p = normalize_win_vpk_path(p);
        if self.workshop_junctioned {
            if let Some(rel) = strip_win_dir_prefix(&norm_p, &self.norm_workshop) {
                push_unique_path(out, format!(r"{}\{rel}", self.engine_workshop));
                return;
            }
            if let Some(rel) = strip_win_dir_prefix(&norm_p, &self.engine_workshop) {
                push_unique_path(out, format!(r"{}\{rel}", self.norm_workshop));
                return;
            }
        }
        if self.loading_junctioned {
            if let Some(rel) = strip_win_dir_prefix(&norm_p, &self.norm_loading) {
                push_unique_path(out, format!(r"{}\{rel}", self.engine_addons));
            } else if let Some(rel) = strip_win_dir_prefix(&norm_p, &self.engine_addons) {
                push_unique_path(out, format!(r"{}\{rel}", self.norm_loading));
            }
        }
    }
}

/// Resolves NTFS junction / symlink equivalence between a configured directory (`cfg.loading_dir` /
/// `cfg.workshop_dir`) and L4D2's `<mod_dir>\addons` so VPK paths match across junctions.
pub(super) fn expand_engine_path_aliases(
    paths: &[String],
    cfg: &AppConfig,
    mod_dir: &str,
) -> Vec<String> {
    if paths.is_empty() {
        return Vec::new();
    }
    EnginePathAliasResolver::new(cfg, mod_dir).expand_slice(paths)
}

pub(super) fn path_in_list_with_junctions(
    list: &[String],
    target: &str,
    cfg: &AppConfig,
    mod_dir: &str,
) -> bool {
    if path_in_list(list, target) {
        return true;
    }
    let aliases =
        expand_engine_path_aliases(std::slice::from_ref(&target.to_string()), cfg, mod_dir);
    aliases.iter().any(|alias| path_in_list(list, alias))
}

pub(super) fn check_active_custom_map_unload_conflict(
    current_map: &str,
    candidate_unmounts: &[String],
    all_enabled_vpks: &[String],
    addons_by_id: &HashMap<AddonId, AddonSummary>,
    touched_addons: &[(&AddonSummary, Vec<String>)],
) -> Result<(), CoreError> {
    let current_map = current_map.trim();
    if current_map.is_empty() || is_official_valve_map(current_map) {
        return Ok(());
    }

    let make_err = |title: &str| -> CoreError {
        let title_json = serde_json::to_string(title).unwrap_or_else(|_| "\"\"".to_string());
        let map_json = serde_json::to_string(current_map).unwrap_or_else(|_| "\"\"".to_string());
        CoreError::Conflict(format!(
            r#"{ACTIVE_CUSTOM_MAP_UNLOAD}{{"title":{title_json},"map":{map_json}}}"#
        ))
    };

    for (addon, addon_paths) in touched_addons {
        if !addon.enabled {
            continue;
        }
        let map_listed = addon
            .maps
            .iter()
            .any(|m| m.code.eq_ignore_ascii_case(current_map));
        let pure_mode_only = addon_paths.iter().any(|p| {
            inspect_vpk_mount_scope(Path::new(p))
                .is_ok_and(|sc| sc.has_modes && !sc.has_bsp_maps && !sc.has_missions)
        });
        if map_listed && !pure_mode_only {
            return Err(make_err(&addon.title));
        }
    }

    for vpk_str in candidate_unmounts {
        let vpk_path = Path::new(vpk_str);
        if vpk_backs_active_custom_map(vpk_path, all_enabled_vpks, current_map) {
            let owner_title = addons_by_id
                .values()
                .find(|a| {
                    a.current_path
                        .as_deref()
                        .is_some_and(|cp| paths_eq(cp, vpk_str))
                })
                .map(|a| a.title.as_str())
                .or_else(|| vpk_path.file_name().and_then(|n| n.to_str()))
                .unwrap_or(vpk_str.as_str());
            return Err(make_err(owner_title));
        }
    }

    Ok(())
}

pub(super) fn path_in_list(list: &[String], target: &str) -> bool {
    list.iter().any(|item| paths_eq(item, target))
}

pub(super) fn push_unique_path(list: &mut Vec<String>, path: String) {
    if !path.trim().is_empty() && !path_in_list(list, &path) {
        list.push(path);
    }
}

pub(super) fn is_enabled_vpk_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(".vpk"))
        && path.is_file()
}

pub(super) fn is_sharing_violation_str(msg: &str) -> bool {
    msg.contains("os error 32")
        || msg.contains("32)")
        || msg.contains("另一个程序正在使用此文件")
        || msg.to_ascii_lowercase().contains("used by another process")
}

pub(super) fn is_sharing_violation(err: &CoreError) -> bool {
    match err {
        CoreError::Io(io_err) => io_err.raw_os_error() == Some(32),
        _ => is_sharing_violation_str(&err.to_string()),
    }
}

pub(in crate::engine) fn enrich_secured_batch_report(
    game_manager: &crate::game::GameInstanceManager,
    report: &mut l4a_protocol::AddonBatchReport,
) {
    if matches!(
        game_manager.bridge().probe_running_only(),
        DiscoveredGameProcess::NotRunning
    ) {
        return;
    }
    for item in &mut report.items {
        if let l4a_protocol::AddonOperationOutcome::Failed { error } = &mut item.outcome {
            if is_sharing_violation_str(&error.message) {
                error.message = "game.errors.securedFileLocked".to_string();
            }
        }
    }
}

pub(super) fn collect_startup_locked_set_from_db(
    db: &crate::db::LocalDb,
    cfg: &AppConfig,
) -> StartupLockedSet {
    let mut addon_ids = HashSet::new();
    let mut vpk_paths = HashSet::new();

    if let Ok(addons) = db.list_addons() {
        for addon in addons {
            if addon.install_state == InstallState::Installed && addon.enabled {
                addon_ids.insert(addon.id.clone());
                if let Ok(p) = addon_path(cfg, &addon) {
                    vpk_paths.insert(normalize_lock_vpk_path(&p.to_string_lossy()));
                }
                if let Some(ref cp) = addon.current_path {
                    vpk_paths.insert(normalize_lock_vpk_path(cp));
                }
            }
        }
    }

    fn has_matching_enabled_dir_vpk(
        rows: &[crate::db::repo::PhysicalFileRow],
        chunk_path: &str,
    ) -> bool {
        let Some(parent) = Path::new(chunk_path).parent() else {
            return false;
        };
        let Some(name) = Path::new(chunk_path).file_name().and_then(|s| s.to_str()) else {
            return false;
        };
        let lower = name.to_ascii_lowercase();
        let Some(without_ext) = lower.strip_suffix(".vpk") else {
            return false;
        };
        let Some((stem_lower, digits)) = without_ext.rsplit_once('_') else {
            return false;
        };
        if digits.len() != 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let expected_dir = format!("{stem_lower}_dir.vpk");
        rows.iter().any(|other| {
            other.record.enabled
                && other.record.role == FileRole::RealAddon
                && Path::new(&other.record.path).parent() == Some(parent)
                && other.record.file_name.to_ascii_lowercase() == expected_dir
        })
    }

    if let Ok(rows) = db.list_physical_files() {
        for row in &rows {
            if row.record.enabled
                && (row.record.role != FileRole::Corrupted
                    || has_matching_enabled_dir_vpk(&rows, &row.record.path))
            {
                vpk_paths.insert(normalize_lock_vpk_path(&row.record.path));
            }
        }
    }

    StartupLockedSet {
        addon_ids,
        vpk_paths,
    }
}
