use crate::steam::resolve_l4d2_game_paths;
use l4a_protocol::{normalize_win_vpk_path, strip_win_dir_prefix, AddonSummary, AppConfig};
use l4a_vpk::{normalize_addonlist_key, AddonListFile};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

pub(super) fn resolve_addonlist_context(
    cfg: &AppConfig,
    require_existing_file: bool,
) -> Option<(PathBuf, PathBuf)> {
    if let Some(game_paths) =
        resolve_l4d2_game_paths(Path::new(&cfg.loading_dir), cfg.game_exe_path.as_deref())
    {
        if game_paths.addonlist_path.is_file()
            || (!require_existing_file
                && game_paths.addonlist_path.parent().is_some_and(Path::is_dir))
        {
            return Some((game_paths.addonlist_path, game_paths.addons_dir));
        }
    }
    let loading = Path::new(cfg.loading_dir.trim());
    if !loading.as_os_str().is_empty() {
        if let Some(mod_dir) = loading.parent() {
            let candidate = mod_dir.join("addonlist.txt");
            if candidate.is_file() || (!require_existing_file && mod_dir.is_dir()) {
                return Some((candidate, loading.to_path_buf()));
            }
        }
    }
    None
}

fn relative_addonlist_key(
    full: &str,
    addons_prefix: &str,
    loading_prefix: &str,
    workshop_prefix: &str,
) -> String {
    let norm = normalize_win_vpk_path(full);
    if let Some(rel) = strip_win_dir_prefix(&norm, workshop_prefix) {
        normalize_addonlist_key(&format!("workshop\\{rel}"))
    } else if let Some(rel) = strip_win_dir_prefix(&norm, addons_prefix) {
        normalize_addonlist_key(rel)
    } else if let Some(rel) = strip_win_dir_prefix(&norm, loading_prefix) {
        normalize_addonlist_key(rel)
    } else if let Some(name) = Path::new(full).file_name().and_then(|n| n.to_str()) {
        normalize_addonlist_key(name)
    } else {
        normalize_addonlist_key(&norm)
    }
}

pub(super) struct AddonlistRelMapper {
    addons_prefix: String,
    loading_prefix: String,
    workshop_prefix: String,
}

impl AddonlistRelMapper {
    pub(super) fn new(cfg: &AppConfig, addons_dir: Option<&Path>) -> Self {
        Self {
            addons_prefix: addons_dir
                .map(|d| normalize_win_vpk_path(&d.to_string_lossy()))
                .unwrap_or_default(),
            loading_prefix: normalize_win_vpk_path(&cfg.loading_dir),
            workshop_prefix: normalize_win_vpk_path(&cfg.workshop_dir),
        }
    }

    pub(super) fn rel(&self, full: &str) -> String {
        relative_addonlist_key(
            full,
            &self.addons_prefix,
            &self.loading_prefix,
            &self.workshop_prefix,
        )
    }

    pub(super) fn rel_lower(&self, full: &str) -> String {
        self.rel(full).to_lowercase()
    }

    pub(super) fn indexed_from_rows_and_addons(
        &self,
        physical_rows: &[crate::db::repo::PhysicalFileRow],
        addons: &[AddonSummary],
    ) -> HashSet<String> {
        let mut indexed: HashSet<String> = physical_rows
            .iter()
            .map(|r| self.rel_lower(&r.record.path))
            .collect();
        for addon in addons {
            if let Some(ref cp) = addon.current_path {
                indexed.insert(self.rel_lower(cp));
            }
        }
        indexed
    }
}

#[derive(Default)]
pub(super) struct AddonlistRanks {
    pub(super) rank_by_key: HashMap<String, usize>,
    pub(super) disabled_keys: HashSet<String>,
}

pub(super) fn read_addonlist_ranks(
    addonlist_path: &Path,
    addons_dir: &Path,
    cfg: &AppConfig,
    indexed: &HashSet<String>,
) -> io::Result<AddonlistRanks> {
    let parsed = AddonListFile::read_with_probe(addonlist_path, |key| {
        addonlist_key_exists(key, addons_dir, cfg, Some(indexed), true)
    })?;
    let mut ranks = AddonlistRanks::default();
    for (idx, (key, enabled)) in parsed.entries.into_iter().enumerate() {
        let folded = key.to_lowercase();
        ranks.rank_by_key.entry(folded.clone()).or_insert(idx);
        if !enabled {
            ranks.disabled_keys.insert(folded);
        }
    }
    Ok(ranks)
}

pub(super) struct AddonListUpdate {
    pub(super) path: PathBuf,
    pub(super) original: Option<Vec<u8>>,
    pub(super) list: AddonListFile,
}

/// Probes whether an `addonlist.txt` key matches an existing addon on disk.
/// When `allow_dirs_and_disabled` is true (encoding disambiguation), also matches unpacked
/// directories, `.vpk.disabled` files, and `indexed_rel_lower`; when false (VPK retention),
/// requires a regular file and fails safe on non-`NotFound` metadata errors.
pub(super) fn addonlist_key_exists(
    key: &str,
    addons_dir: &Path,
    cfg: &AppConfig,
    indexed_rel_lower: Option<&HashSet<String>>,
    allow_dirs_and_disabled: bool,
) -> bool {
    let folded = key.to_lowercase();
    if indexed_rel_lower.is_some_and(|idx| idx.contains(&folded)) {
        return true;
    }
    let mut components = key.split('\\');
    if components
        .clone()
        .any(|part| part.is_empty() || part == "." || part == ".." || part.contains([':', '/']))
    {
        return false;
    }
    let is_workshop = components
        .next()
        .is_some_and(|part| part.eq_ignore_ascii_case("workshop"));
    let relative: PathBuf = key.split('\\').collect();
    let workshop_relative: PathBuf = components.collect();
    let is_vpk = folded.ends_with(".vpk");

    let exists_in = |root: &Path, rel: &Path| -> bool {
        if root.as_os_str().is_empty() || rel.as_os_str().is_empty() {
            return false;
        }
        let candidate = root.join(rel);
        if allow_dirs_and_disabled {
            if std::fs::metadata(&candidate).is_ok_and(|meta| meta.is_file() || meta.is_dir()) {
                return true;
            }
            if is_vpk {
                let mut disabled = candidate.into_os_string();
                disabled.push(".disabled");
                if std::fs::metadata(Path::new(&disabled)).is_ok_and(|meta| meta.is_file()) {
                    return true;
                }
            }
            false
        } else {
            match std::fs::metadata(&candidate) {
                Ok(meta) => meta.is_file(),
                Err(err) => err.kind() != io::ErrorKind::NotFound,
            }
        }
    };

    exists_in(addons_dir, &relative)
        || exists_in(Path::new(&cfg.loading_dir), &relative)
        || (is_workshop && exists_in(Path::new(&cfg.workshop_dir), &workshop_relative))
}

pub(super) fn reconcile_addonlist(
    cfg: &AppConfig,
    on_disk_full_paths: &[String],
    activated_full_paths: &[String],
    desired_full_paths: &mut Vec<String>,
    require_existing_file: bool,
    priority_order: Option<(&[String], &[String])>,
) -> io::Result<Option<AddonListUpdate>> {
    let Some((addonlist_path, addons_dir)) = resolve_addonlist_context(cfg, require_existing_file)
    else {
        return Ok(None);
    };
    let mapper = AddonlistRelMapper::new(cfg, Some(&addons_dir));

    let mut rel_on_disk: Vec<_> = on_disk_full_paths.iter().map(|p| mapper.rel(p)).collect();
    let rel_activated: Vec<_> = activated_full_paths.iter().map(|p| mapper.rel(p)).collect();
    let indexed: HashSet<_> = rel_on_disk.iter().map(|key| key.to_lowercase()).collect();
    let source = AddonListFile::read_source_with_probe(&addonlist_path, |key| {
        addonlist_key_exists(key, &addons_dir, cfg, Some(&indexed), true)
    })?;
    let (original, mut list) = match source {
        Some(src) => (Some(src.raw_bytes), AddonListFile::parse(&src.text)),
        None => (None, AddonListFile::default()),
    };
    // The game can save entries before the next workspace scan finds their VPKs.
    rel_on_disk.extend(list.entries.iter().filter_map(|(key, _)| {
        let folded = key.to_lowercase();
        (folded.ends_with(".vpk")
            && !indexed.contains(&folded)
            && addonlist_key_exists(key, &addons_dir, cfg, None, false))
        .then(|| key.clone())
    }));
    list.reconcile_vpks(&rel_on_disk, &rel_activated);
    if let Some((prioritized_real, dummy_paths)) = priority_order {
        let rel_prioritized: Vec<_> = prioritized_real.iter().map(|p| mapper.rel(p)).collect();
        let rel_dummies: Vec<_> = dummy_paths.iter().map(|p| mapper.rel(p)).collect();
        list.reorder_by_priority(&rel_prioritized, &rel_dummies);
    }
    let disabled: HashSet<_> = list
        .entries
        .iter()
        .filter(|(_, enabled)| !enabled)
        .map(|(key, _)| key.to_lowercase())
        .collect();
    desired_full_paths.retain(|path| !disabled.contains(&mapper.rel_lower(path)));
    Ok(Some(AddonListUpdate {
        path: addonlist_path,
        original,
        list,
    }))
}

pub(super) fn write_addonlist(plan: Option<AddonListUpdate>) -> io::Result<()> {
    if let Some(update) = plan {
        update
            .list
            .write_if_unchanged(&update.path, update.original.as_deref())?;
    }
    Ok(())
}
