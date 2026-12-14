use std::collections::HashSet;

use l4a_protocol::{head_mounted_vpks, HotplugVpkScope};

use super::{
    normalize_win_path, vpk_match_key, vpk_paths_equivalent, EngineBackend, EngineObservation,
    HookStateMachine,
};

/// Matches `engine.dll!ShouldLoadAddons` VPK path casing (`g:\steamlibrary\...\left4dead2\addons\File.vpk`):
/// `filesystem_stdio.dll`'s `AddVPKFile`, `ReorderOrAddVPKFile`, and `RemoveVPKFile` all compare `m_VPKFiles`
/// entries using case-sensitive `strcmp` (`+0x241F0`), while `ShouldLoadAddons` always lowercases the directory
/// prefix and preserves only the filename casing. Lowercasing the directory prefix prevents duplicate
/// `CPackedStore` mounts (which otherwise double map-load I/O and execute `scriptedmode_addon.nut` twice,
/// triggering infinite `ScriptMode_Init` recursion in addons such as `Left4Lib` + `Admin System`).
pub fn canonicalize_engine_vpk_path(raw: &str) -> String {
    let norm = normalize_win_path(raw);
    match norm.rfind('\\') {
        Some(sep_idx) => {
            let dir_lower = norm[..=sep_idx].to_lowercase();
            format!("{dir_lower}{}", &norm[sep_idx + 1..])
        }
        None => norm,
    }
}

pub(super) fn dedup_normalized_paths(paths: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(paths.len());
    for raw in paths {
        let norm = normalize_win_path(raw);
        if norm.is_empty() {
            continue;
        }
        let key = vpk_match_key(&norm);
        if seen.insert(key) {
            out.push(norm);
        }
    }
    out
}

impl<B: EngineBackend> HookStateMachine<B> {
    pub(super) fn override_mounts_for_reconcile(&self) -> Vec<String> {
        self.desired_enabled_addon_vpks
            .iter()
            .filter(|path| {
                matches!(
                    self.vpk_scopes.get(&vpk_match_key(path)),
                    Some(HotplugVpkScope::Global | HotplugVpkScope::Mode)
                ) && self
                    .hotplug_override_vpks
                    .iter()
                    .any(|saved| vpk_paths_equivalent(saved, path))
            })
            .cloned()
            .collect()
    }

    pub(super) fn unmounts_for_reconcile(
        &self,
        obs: &EngineObservation,
        restricted: bool,
    ) -> Vec<String> {
        let affected_paths: Vec<_> = obs
            .mounted_vpks
            .iter()
            .filter(|path| {
                let scope = self.vpk_scopes.get(&vpk_match_key(path));
                let disabled = self
                    .session_unmounted_vpks
                    .iter()
                    .any(|saved| vpk_paths_equivalent(saved, path));
                let restricted_mount = restricted
                    && (scope == Some(&HotplugVpkScope::Global)
                        || (obs.sv_pure_level >= 2 && scope == Some(&HotplugVpkScope::Mode))
                        || self
                            .hotplug_override_vpks
                            .iter()
                            .any(|saved| vpk_paths_equivalent(saved, path)));
                if disabled {
                    return true;
                }
                if !restricted_mount {
                    return false;
                }
                match scope {
                    Some(HotplugVpkScope::Global) => true,
                    Some(HotplugVpkScope::Mode) => obs.sv_pure_level >= 2,
                    Some(HotplugVpkScope::Selective { maps }) => {
                        !obs.level_name_short.trim().is_empty()
                            && (obs.is_in_game || !restricted)
                            && maps
                                .iter()
                                .all(|map| !map.eq_ignore_ascii_case(obs.level_name_short.trim()))
                    }
                    _ => true,
                }
            })
            .cloned()
            .collect();
        dedup_normalized_paths(&affected_paths)
    }

    /// Mounts/reorders an ordered slice `[v0, v1, ..., vN]` at `m_VPKFiles` HEAD (`PATH_ADD_TO_HEAD = 0`)
    /// by iterating in reverse so `v0` ends up at `m_VPKFiles[0]` (highest priority), ahead of `pak01_dir.vpk`.
    /// Canonicalizes directory prefixes to lowercase and purges any differently-cased `strcmp` duplicates.
    /// Returns `true` if any existing on-disk path could not be encoded in the active Windows `CP_ACP` (and had no 8.3 short path).
    pub(super) fn mount_ordered_at_head(
        &mut self,
        ordered_paths: &[String],
        currently_mounted: &[String],
    ) -> bool {
        let mut skipped_non_acp = false;
        for path in ordered_paths.iter().rev() {
            if !self.backend.path_exists_on_disk(path) {
                continue;
            }
            if !self.backend.can_encode_vpk_path(path) {
                skipped_non_acp = true;
                continue;
            }
            let canonical = canonicalize_engine_vpk_path(path);
            let final_path = if currently_mounted.iter().any(|m| m == &canonical) {
                canonical
            } else if let Some(existing_lower_dir) = currently_mounted.iter().find(|m| {
                vpk_paths_equivalent(m, &canonical)
                    && m.rfind('\\')
                        .is_some_and(|idx| m[..idx].chars().all(|c| !c.is_ascii_uppercase()))
            }) {
                existing_lower_dir.clone()
            } else {
                canonical
            };

            for mounted in currently_mounted {
                if vpk_paths_equivalent(mounted, &final_path) && mounted != &final_path {
                    self.backend.remove_vpk(mounted);
                }
            }
            self.backend.reorder_or_add_vpk_head(&final_path);
        }
        skipped_non_acp
    }

    /// Builds the unified ordered addon list `[v0, ..., vN]` to place at `m_VPKFiles` HEAD
    /// when at the Main Menu (`!is_connected`), where `ShouldLoadAddons(0, NULL, NULL, 0)` mounts
    /// all enabled addons (`eAddonType == 0`, `1`, and `2`).
    pub(super) fn build_target_head_order(&self, norm_mounts: &[String]) -> Vec<String> {
        if self.desired_enabled_addon_vpks.is_empty() {
            return norm_mounts.to_vec();
        }
        let mut out = self.desired_enabled_addon_vpks.clone();
        let mut seen: HashSet<String> = out.iter().map(|p| vpk_match_key(p)).collect();
        for mount in norm_mounts {
            let k = vpk_match_key(mount);
            if seen.insert(k) {
                out.push(mount.clone());
            }
        }
        out
    }

    /// Builds the ordered addon list `[v0, ..., vN]` to place at `m_VPKFiles` HEAD while in-game
    /// (`is_connected == true`), strictly preserving `engine.dll!ShouldLoadAddons` selective
    /// campaign/mode scoping on both dedicated servers (`!sv.IsActive()`, where inactive campaigns
    /// are unmounted) and local singleplayer/listen servers (`sv.IsActive() != 0`, where
    /// `+0x17B917` mounts inactive campaigns at `PATH_ADD_TO_TAIL = 1` *behind* `pak01_dir.vpk`):
    /// - Only treats entries in `head_mounted_vpks(currently_mounted)` (ahead of the first official
    ///   `pak01_dir.vpk`) as active in-map mounts, NEVER hoisting tail-mounted dormant campaigns
    ///   ahead of `pak01_dir.vpk`.
    /// - Preserves the exact relative priority of `(head_mounted ∪ active_mounts) \ unmounting`
    ///   according to `desired_enabled_addon_vpks` (falling back to existing `head_mounted` order
    ///   for any active mounts not listed in `desired_enabled_addon_vpks`).
    pub(super) fn build_in_game_head_order(
        &self,
        active_mounts: &[String],
        currently_mounted: &[String],
        unmounting: &[String],
    ) -> Vec<String> {
        if self.desired_enabled_addon_vpks.is_empty() {
            return active_mounts.to_vec();
        }
        let head_mounted = head_mounted_vpks(currently_mounted);
        let mount_keys: HashSet<String> = active_mounts.iter().map(|p| vpk_match_key(p)).collect();
        let head_mounted_keys: HashSet<String> =
            head_mounted.iter().map(|p| vpk_match_key(p)).collect();
        let unmount_keys: HashSet<String> = unmounting.iter().map(|p| vpk_match_key(p)).collect();

        let mut out = Vec::with_capacity(active_mounts.len() + head_mounted.len());
        let mut seen = HashSet::new();

        for desired in &self.desired_enabled_addon_vpks {
            let k = vpk_match_key(desired);
            if k.is_empty() {
                continue;
            }
            let eligible = mount_keys.contains(&k)
                || (head_mounted_keys.contains(&k) && !unmount_keys.contains(&k));
            if eligible && seen.insert(k) {
                out.push(desired.clone());
            }
        }

        for mount in active_mounts {
            let k = vpk_match_key(mount);
            if !k.is_empty() && seen.insert(k) {
                out.push(mount.clone());
            }
        }

        out
    }

    /// Unmounts all requested VPKs by calling `RemoveVPKFile` on both the normalized caller path
    /// and any case-insensitively matching entry from `GetVPKFileNames()`.
    pub(super) fn unmount_paths_internal(
        &mut self,
        requested: &[String],
        currently_mounted: &[String],
        record_session_unmount: bool,
    ) -> Vec<String> {
        let normalized_requests = dedup_normalized_paths(requested);
        if normalized_requests.is_empty() {
            return Vec::new();
        }

        let mut unmounted = Vec::new();
        for norm in &normalized_requests {
            let mut matched_mounted: Vec<String> = Vec::new();
            for mounted in currently_mounted {
                if vpk_paths_equivalent(mounted, norm) {
                    matched_mounted.push(mounted.clone());
                }
            }

            self.backend.remove_vpk(norm);
            for exact_mounted in &matched_mounted {
                if exact_mounted != norm {
                    self.backend.remove_vpk(exact_mounted);
                }
            }

            if record_session_unmount {
                self.add_session_unmounted(norm);
            }

            if !matched_mounted.is_empty() {
                unmounted.push(norm.clone());
            }
        }

        unmounted
    }
}
