use crate::dummy::{inspect_dummy_vpk, DummyInspection};
use crate::kv::parse_key_values;
use crate::metadata::{decode_vpk_text, extract_mission_info_from_kv};
use crate::reader::{parse_vpk, read_vpk_entry_from_path, VpkReadError};
use l4a_protocol::{
    head_mounted_vpks, win_vpk_paths_eq, HotplugReloadHints, HotplugVpkScope, HotplugVpkScopeEntry,
};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::Path;

/// Official Valve L4D2 `.bsp` map stems across `left4dead2`, `left4dead2_dlc1..3`, and `update`.
/// Mirrors `engine.dll!ShouldLoadAddons` (`+0x17B7C2..+0x17B7E3`), where `L4D2C1`..`L4D2C14`
/// unconditionally suppress `eAddonType == 1` (`ADDON_MISSION`) custom campaign VPKs.
const OFFICIAL_VALVE_MAPS: &[&str] = &[
    "c10m1_caves",
    "c10m2_drainage",
    "c10m3_ranchhouse",
    "c10m4_mainstreet",
    "c10m5_houseboat",
    "c11m1_greenhouse",
    "c11m2_offices",
    "c11m3_garage",
    "c11m4_terminal",
    "c11m5_runway",
    "c12m1_hilltop",
    "c12m2_traintunnel",
    "c12m3_bridge",
    "c12m4_barn",
    "c12m5_cornfield",
    "c13m1_alpinecreek",
    "c13m2_southpinestream",
    "c13m3_memorialbridge",
    "c13m4_cutthroatcreek",
    "c14m1_junkyard",
    "c14m2_lighthouse",
    "c1m1_hotel",
    "c1m2_streets",
    "c1m3_mall",
    "c1m4_atrium",
    "c2m1_highway",
    "c2m2_fairgrounds",
    "c2m3_coaster",
    "c2m4_barns",
    "c2m5_concert",
    "c3m1_plankcountry",
    "c3m2_swamp",
    "c3m3_shantytown",
    "c3m4_plantation",
    "c4m1_milltown_a",
    "c4m2_sugarmill_a",
    "c4m3_sugarmill_b",
    "c4m4_milltown_b",
    "c4m5_milltown_escape",
    "c5m1_waterfront",
    "c5m1_waterfront_sndscape",
    "c5m2_park",
    "c5m3_cemetery",
    "c5m4_quarter",
    "c5m5_bridge",
    "c6m1_riverbank",
    "c6m2_bedlam",
    "c6m3_port",
    "c7m1_docks",
    "c7m2_barge",
    "c7m3_port",
    "c8m1_apartment",
    "c8m2_subway",
    "c8m3_sewers",
    "c8m4_interior",
    "c8m5_rooftop",
    "c9m1_alleys",
    "c9m2_lots",
    "credits",
    "curling_stadium",
    "tutorial_standards",
    "tutorial_standards_vs",
];

pub fn is_official_valve_map(map_code: &str) -> bool {
    let lower = map_code.trim().to_ascii_lowercase();
    OFFICIAL_VALVE_MAPS.binary_search(&lower.as_str()).is_ok()
}

/// Selective mounting metadata replicating `engine.dll!FileSystem_UpdateAddonPaths` (`+0x17D260..+0x17D7C6`)
/// and `ShouldLoadAddons` (`+0x17B770..+0x17B958`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VpkMountScope {
    /// Contains `missions/*.txt` (`eAddonType == 1` in `g_AddonInfo`).
    pub has_missions: bool,
    /// Contains `modes/*.txt` (`eAddonType == 2` in `g_AddonInfo`).
    pub has_modes: bool,
    /// Contains `maps/*.bsp`.
    pub has_bsp_maps: bool,
    /// CRC32 of root `addoninfo.txt` from the VPK directory header (`engine.dll` `+0x17D486` promotes
    /// companion asset VPKs sharing a mission VPK's `addoninfo.txt` CRC to `eAddonType = 1`).
    pub addoninfo_crc: Option<u32>,
    /// Lowercased custom map stems declared in `missions/*.txt` or `maps/*.bsp` (excluding official
    /// Valve maps so mutation packs listing `c1m1_hotel`..`c14m2_lighthouse` never match official campaigns).
    pub custom_map_codes: Vec<String>,
}

/// Inspects a VPK's selective campaign/mode scope by reading its directory header and (if present)
/// `missions/*.txt` definitions. Dummy placeholder VPKs return an empty default scope.
pub fn inspect_vpk_mount_scope(path: &Path) -> Result<VpkMountScope, VpkReadError> {
    if matches!(inspect_dummy_vpk(path), DummyInspection::Dummy(_)) {
        return Ok(VpkMountScope::default());
    }
    let mut archive = parse_vpk(path)?;
    let mut scope = VpkMountScope::default();
    let mut mission_keys = Vec::new();
    let mut seen_codes = HashSet::new();

    for (raw_key, entry) in &archive.entries {
        let norm = raw_key.trim().replace('\\', "/").to_ascii_lowercase();
        if norm == "addoninfo.txt" {
            scope.addoninfo_crc = Some(entry.crc);
        } else if norm.starts_with("missions/") && norm.ends_with(".txt") {
            scope.has_missions = true;
            mission_keys.push(raw_key.clone());
        } else if norm.starts_with("modes/") && norm.ends_with(".txt") {
            scope.has_modes = true;
        } else if norm.starts_with("maps/") && norm.ends_with(".bsp") {
            scope.has_bsp_maps = true;
            if let Some(stem) = Path::new(&norm).file_stem().and_then(|s| s.to_str()) {
                if !stem.is_empty()
                    && !is_official_valve_map(stem)
                    && seen_codes.insert(stem.to_string())
                {
                    scope.custom_map_codes.push(stem.to_string());
                }
            }
        }
    }

    for key in &mission_keys {
        if let Some(entry) = archive.entries.get(key) {
            if let Ok(bytes) = read_vpk_entry_from_path(path, &mut archive.file, entry) {
                let kv = parse_key_values(&decode_vpk_text(&bytes));
                let (parsed_maps, _) = extract_mission_info_from_kv(&kv);
                for m in parsed_maps {
                    let code = m.code.trim().to_ascii_lowercase();
                    if !code.is_empty()
                        && !is_official_valve_map(&code)
                        && seen_codes.insert(code.clone())
                    {
                        scope.custom_map_codes.push(code);
                    }
                }
            }
        }
    }

    Ok(scope)
}

/// Server-enforced custom content / purity policy observed from `SVC_ServerInfo` and
/// `CClientState::m_pPureServerWhitelist`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ServerAddonPolicy {
    /// `true` when `SVC_ServerInfo::m_bIsVanilla` is set (`cfg/addonconfig.cfg` `RestrictAddons == 1`,
    /// e.g. default `versus`, `scavenge`, `mutation15`, or server plugins such as `l4d2_addons_eclipse`).
    pub server_vanilla_mode: bool,
    /// Active server `sv_pure` level (`0` = no whitelist, `1` = `pure_server_whitelist.txt`, `2` = strict Steam-only).
    pub sv_pure_level: u8,
}

impl ServerAddonPolicy {
    pub fn restricts_third_party_addons(&self) -> bool {
        self.server_vanilla_mode || self.sv_pure_level > 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InGameVpkMountPlan {
    /// VPKs eligible to be mounted in `m_VPKFiles` for the currently active map.
    pub mount_vpks: Vec<String>,
    /// Enabled campaign/mode VPKs intentionally left unmounted in the current map so bundled
    /// campaign-scoped asset overrides (such as custom pain pills/weapons) do not leak across maps.
    pub deferred_selective_vpks: Vec<String>,
    /// Enabled third-party VPKs suppressed because the active server enforces `RestrictAddons`
    /// (`SVC_ServerInfo::m_bIsVanilla`) or `sv_pure` (`1`/`2`).
    pub deferred_server_restricted_vpks: Vec<String>,
    /// Currently mounted pure campaign/BSP VPKs belonging to a *different* campaign (populated when
    /// `evict_stray_campaigns == true` during manual full resync to heal polluted sessions).
    pub stray_mounted_campaign_vpks: Vec<String>,
    /// Currently mounted third-party VPKs that violate the active server's `RestrictAddons` or
    /// `sv_pure` policy and must be unmounted from `m_VPKFiles`.
    pub restricted_mounted_vpks: Vec<String>,
}

fn same_vpk_path(a: &str, b: &str) -> bool {
    win_vpk_paths_eq(a, b)
}

/// Checks whether `candidate_vpk` provides the active custom `.bsp` map or is a companion asset
/// VPK (sharing `addoninfo.txt` CRC32) for the custom campaign currently running on `current_map`.
///
/// Always returns `false` on official Valve maps (`c1m1_hotel`..`c14m2_lighthouse`) and on pure
/// `modes/*.txt` mutation addons that ship no `.bsp` / custom campaign maps.
pub fn vpk_backs_active_custom_map(
    candidate_vpk: &Path,
    all_enabled_vpks: &[String],
    current_map: &str,
) -> bool {
    let map_norm = current_map.trim().to_ascii_lowercase();
    if map_norm.is_empty() || is_official_valve_map(&map_norm) {
        return false;
    }
    let Ok(scope) = inspect_vpk_mount_scope(candidate_vpk) else {
        return false;
    };
    if (scope.has_bsp_maps || scope.has_missions)
        && scope.custom_map_codes.iter().any(|c| c == &map_norm)
    {
        return true;
    }
    if !scope.has_missions && !scope.has_modes && !scope.has_bsp_maps {
        if let Some(crc) = scope.addoninfo_crc {
            for enabled_path in all_enabled_vpks {
                let p = Path::new(enabled_path);
                if let Ok(other) = inspect_vpk_mount_scope(p) {
                    if other.addoninfo_crc == Some(crc)
                        && (other.has_missions || other.has_bsp_maps)
                        && other.custom_map_codes.iter().any(|c| c == &map_norm)
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn campaign_maps_by_companion_crc(
    all_enabled_vpks: &[String],
    candidate_companion_crcs: &HashSet<u32>,
) -> HashMap<u32, Vec<String>> {
    let mut companion_mission_maps: HashMap<u32, Vec<String>> = HashMap::new();
    if !candidate_companion_crcs.is_empty() {
        for enabled_path in all_enabled_vpks {
            let Ok(mut archive) = parse_vpk(Path::new(enabled_path)) else {
                continue;
            };
            let mut ainfo_crc = None;
            let mut mission_keys = Vec::new();
            let mut bsp_stems = Vec::new();
            for (raw_key, entry) in &archive.entries {
                let norm = raw_key.trim().replace('\\', "/").to_ascii_lowercase();
                if norm == "addoninfo.txt" {
                    ainfo_crc = Some(entry.crc);
                } else if norm.starts_with("missions/") && norm.ends_with(".txt") {
                    mission_keys.push(raw_key.clone());
                } else if norm.starts_with("maps/") && norm.ends_with(".bsp") {
                    if let Some(stem) = Path::new(&norm).file_stem().and_then(|s| s.to_str()) {
                        if !stem.is_empty() && !is_official_valve_map(stem) {
                            bsp_stems.push(stem.to_string());
                        }
                    }
                }
            }
            let Some(crc) = ainfo_crc.filter(|c| candidate_companion_crcs.contains(c)) else {
                continue;
            };
            if mission_keys.is_empty() && bsp_stems.is_empty() {
                continue;
            }
            let entry_maps = companion_mission_maps.entry(crc).or_default();
            for stem in bsp_stems {
                if !entry_maps.iter().any(|c| c == &stem) {
                    entry_maps.push(stem);
                }
            }
            for key in &mission_keys {
                if let Some(entry) = archive.entries.get(key) {
                    if let Ok(bytes) =
                        read_vpk_entry_from_path(Path::new(enabled_path), &mut archive.file, entry)
                    {
                        let kv = parse_key_values(&decode_vpk_text(&bytes));
                        let (parsed_maps, _) = extract_mission_info_from_kv(&kv);
                        for m in parsed_maps {
                            let code = m.code.trim().to_ascii_lowercase();
                            if !code.is_empty()
                                && !is_official_valve_map(&code)
                                && !entry_maps.iter().any(|c| c == &code)
                            {
                                entry_maps.push(code);
                            }
                        }
                    }
                }
            }
        }
    }
    companion_mission_maps
}

/// Classifies the paths the hook may need to reconcile on a later map.
pub fn inspect_hotplug_vpk_scopes(
    paths: &[String],
    all_enabled_vpks: &[String],
) -> Vec<HotplugVpkScopeEntry> {
    let inspected: Vec<_> = paths
        .iter()
        .map(|path| {
            let scope = if Path::new(path).is_file() {
                inspect_vpk_mount_scope(Path::new(path))
            } else {
                inspect_vpk_mount_scope(Path::new(&format!("{path}.disabled")))
            };
            (path.clone(), scope.ok())
        })
        .collect();
    let companion_crcs = inspected
        .iter()
        .filter_map(|(_, scope)| scope.as_ref())
        .filter(|scope| !scope.has_missions && !scope.has_bsp_maps && !scope.has_modes)
        .filter_map(|scope| scope.addoninfo_crc)
        .collect();
    let companion_maps = campaign_maps_by_companion_crc(all_enabled_vpks, &companion_crcs);
    inspected
        .into_iter()
        .map(|(path, scope)| {
            let scope = match scope {
                None => HotplugVpkScope::Unknown,
                Some(scope) if scope.has_missions || scope.has_bsp_maps => {
                    campaign_hotplug_scope(scope.custom_map_codes)
                }
                Some(scope) if scope.has_modes => HotplugVpkScope::Mode,
                Some(scope) => scope
                    .addoninfo_crc
                    .and_then(|crc| companion_maps.get(&crc))
                    .map_or(HotplugVpkScope::Global, |maps| {
                        campaign_hotplug_scope(maps.clone())
                    }),
            };
            HotplugVpkScopeEntry { path, scope }
        })
        .collect()
}

fn campaign_hotplug_scope(maps: Vec<String>) -> HotplugVpkScope {
    if maps.is_empty() {
        HotplugVpkScope::Unknown
    } else {
        HotplugVpkScope::Selective { maps }
    }
}

/// Filters candidate in-game `mount_vpks` according to `engine.dll!ShouldLoadAddons`'s selective
/// campaign/mode rules under an unrestricted server (`ServerAddonPolicy::default()`).
pub fn plan_in_game_vpk_mounts(
    candidates: &[String],
    all_enabled_vpks: &[String],
    already_mounted_vpks: &[String],
    current_map: &str,
    evict_stray_campaigns: bool,
) -> InGameVpkMountPlan {
    plan_in_game_vpk_mounts_with_policy(
        candidates,
        all_enabled_vpks,
        already_mounted_vpks,
        current_map,
        evict_stray_campaigns,
        ServerAddonPolicy::default(),
    )
}

/// Filters candidate in-game `mount_vpks` according to both:
/// 1. Server purity / competitive restrictions (`SVC_ServerInfo::m_bIsVanilla` from `addonconfig.cfg`
///    `RestrictAddons` and `sv_pure` `1`/`2`), and
/// 2. `engine.dll!ShouldLoadAddons`'s selective campaign/companion/mode scoping:
///    - Global addons (`eAddonType == 0`: skins, models, materials, sounds, scripts, HUD) mount in
///      every map when unrestricted, and are **completely blocked** (and evicted if mounted) when
///      `policy.restricts_third_party_addons()` is `true` — matching `ShouldLoadAddons(1, ...)`
///      (`engine.dll+0x17B8CC`) and preventing `CLC_FileCRCCheck` pure-server kicks.
///    - Selective campaign/companion/BSP VPKs (`eAddonType == 1`) only mount when `current_map` is a
///      custom map belonging to that campaign (under `server_vanilla_mode`, custom campaigns still run
///      their own `.bsp`/assets per `addonconfig.cfg`, whereas on official Valve maps `c1m1`..`c14m2`
///      zero third-party VPKs mount; under `sv_pure == 2`, only an already-mounted active custom map
///      VPK is preserved).
pub fn plan_in_game_vpk_mounts_with_policy(
    candidates: &[String],
    all_enabled_vpks: &[String],
    already_mounted_vpks: &[String],
    current_map: &str,
    evict_stray_campaigns: bool,
    policy: ServerAddonPolicy,
) -> InGameVpkMountPlan {
    let restricts_addons = policy.restricts_third_party_addons();
    let map_norm = current_map.trim().to_ascii_lowercase();
    let map_unknown_loading = map_norm.is_empty();
    if map_unknown_loading && restricts_addons {
        let mut restricted_mounted = Vec::new();
        for mounted in already_mounted_vpks {
            if (candidates.iter().any(|c| same_vpk_path(c, mounted))
                || all_enabled_vpks.iter().any(|e| same_vpk_path(e, mounted)))
                && !restricted_mounted
                    .iter()
                    .any(|m: &String| same_vpk_path(m, mounted))
            {
                restricted_mounted.push(mounted.clone());
            }
        }
        return InGameVpkMountPlan {
            mount_vpks: Vec::new(),
            deferred_server_restricted_vpks: candidates.to_vec(),
            restricted_mounted_vpks: restricted_mounted,
            ..Default::default()
        };
    }

    let evict_stray_campaigns = evict_stray_campaigns && !map_unknown_loading;
    let head_mounted = head_mounted_vpks(already_mounted_vpks);

    // Build evaluation list: all explicit `candidates` (`is_candidate = true`), plus:
    // - when server restricts addons: any `already_mounted_vpks` entry known to be a managed enabled
    //   addon so stale mounted skins/replacements are always evicted even during incremental syncs;
    // - when `evict_stray_campaigns` is requested: any `head_mounted` managed addon so accidentally
    //   head-mounted foreign campaigns are evicted while dormant `PATH_ADD_TO_TAIL` campaigns behind
    //   `pak01_dir.vpk` (placed there natively by `ShouldLoadAddons` on local servers) stay untouched.
    let mut eval_items: Vec<(String, bool)> =
        candidates.iter().map(|c| (c.clone(), true)).collect();
    if restricts_addons {
        for mounted in already_mounted_vpks {
            if !eval_items.iter().any(|(p, _)| same_vpk_path(p, mounted))
                && all_enabled_vpks.iter().any(|e| same_vpk_path(e, mounted))
            {
                eval_items.push((mounted.clone(), false));
            }
        }
    } else if evict_stray_campaigns {
        for mounted in head_mounted {
            if !eval_items.iter().any(|(p, _)| same_vpk_path(p, mounted))
                && all_enabled_vpks.iter().any(|e| same_vpk_path(e, mounted))
            {
                eval_items.push((mounted.clone(), false));
            }
        }
    }

    let mut inspected: Vec<(String, Option<VpkMountScope>, bool, bool, bool)> =
        Vec::with_capacity(eval_items.len());
    let mut candidate_companion_crcs: HashSet<u32> = HashSet::new();

    for (path_str, is_candidate) in eval_items {
        let is_head_mounted = head_mounted.iter().any(|m| same_vpk_path(m, &path_str));
        let is_any_mounted = is_head_mounted
            || already_mounted_vpks
                .iter()
                .any(|m| same_vpk_path(m, &path_str));
        if is_head_mounted && !evict_stray_campaigns && !restricts_addons {
            inspected.push((path_str, None, true, true, is_candidate));
            continue;
        }
        let scope = inspect_vpk_mount_scope(Path::new(&path_str)).ok();
        if let Some(ref sc) = scope {
            if !sc.has_missions && !sc.has_modes && !sc.has_bsp_maps {
                if let Some(crc) = sc.addoninfo_crc {
                    candidate_companion_crcs.insert(crc);
                }
            }
        }
        inspected.push((
            path_str,
            scope,
            is_head_mounted,
            is_any_mounted,
            is_candidate,
        ));
    }

    let companion_mission_maps =
        campaign_maps_by_companion_crc(all_enabled_vpks, &candidate_companion_crcs);

    let official_map = is_official_valve_map(&map_norm);
    let mut plan = InGameVpkMountPlan::default();

    for (path_str, maybe_scope, is_head_mounted, is_any_mounted, is_candidate) in inspected {
        let Some(scope) = maybe_scope else {
            // Already head-mounted, `!evict_stray_campaigns`, and `!restricts_addons` (or unreadable VPK):
            if restricts_addons {
                if is_any_mounted {
                    plan.restricted_mounted_vpks.push(path_str.clone());
                }
                if is_candidate {
                    plan.deferred_server_restricted_vpks.push(path_str);
                }
            } else if is_candidate {
                plan.mount_vpks.push(path_str);
            }
            continue;
        };

        let companion_maps = (!scope.has_missions && !scope.has_modes && !scope.has_bsp_maps)
            .then(|| {
                scope
                    .addoninfo_crc
                    .and_then(|crc| companion_mission_maps.get(&crc))
            })
            .flatten();

        let is_campaign_or_bsp =
            scope.has_missions || scope.has_bsp_maps || companion_maps.is_some();

        if !is_campaign_or_bsp && !scope.has_modes {
            // Global third-party addon (`eAddonType == 0`: skins, models, materials, sounds, scripts, HUD):
            if restricts_addons {
                if is_any_mounted {
                    plan.restricted_mounted_vpks.push(path_str.clone());
                }
                if is_candidate {
                    plan.deferred_server_restricted_vpks.push(path_str);
                }
            } else if is_candidate {
                plan.mount_vpks.push(path_str);
            }
            continue;
        }

        let matches_custom_map = !map_unknown_loading
            && !official_map
            && (scope.custom_map_codes.iter().any(|c| c == &map_norm)
                || companion_maps.is_some_and(|codes| codes.iter().any(|c| c == &map_norm)));

        if scope.has_modes {
            // Mutation mode VPK (`eAddonType == 2`): only `is_head_mounted` indicates `ShouldLoadAddons`
            // activated this mode for the current session (tail-mounted modes behind `pak01_dir.vpk`
            // on local servers are dormant).
            let allowed_in_mode = if policy.sv_pure_level >= 2 {
                is_head_mounted && matches_custom_map
            } else if restricts_addons {
                is_head_mounted
            } else {
                is_head_mounted || matches_custom_map
            };

            if allowed_in_mode {
                if is_candidate {
                    plan.mount_vpks.push(path_str);
                }
            } else {
                if restricts_addons
                    && !matches_custom_map
                    && (is_head_mounted || (policy.sv_pure_level >= 2 && is_any_mounted))
                {
                    plan.restricted_mounted_vpks.push(path_str.clone());
                }
                if is_candidate {
                    if restricts_addons {
                        plan.deferred_server_restricted_vpks.push(path_str);
                    } else {
                        plan.deferred_selective_vpks.push(path_str);
                    }
                }
            }
            continue;
        }

        // Pure campaign / companion / BSP VPK (`eAddonType == 1`):
        let has_known_custom_maps = !scope.custom_map_codes.is_empty()
            || companion_maps.is_some_and(|codes| !codes.is_empty());

        let allowed_campaign = if policy.sv_pure_level >= 2 {
            // Strict `sv_pure 2`: only preserve an already head-mounted custom map VPK for the active custom map.
            is_head_mounted && (matches_custom_map || map_unknown_loading)
        } else {
            matches_custom_map
                || (is_head_mounted
                    && (map_unknown_loading || (!official_map && !has_known_custom_maps)))
        };

        if allowed_campaign {
            if is_candidate {
                plan.mount_vpks.push(path_str);
            }
        } else {
            if restricts_addons {
                if !matches_custom_map
                    && (is_head_mounted || (policy.sv_pure_level >= 2 && is_any_mounted))
                {
                    plan.restricted_mounted_vpks.push(path_str.clone());
                }
            } else if evict_stray_campaigns && is_head_mounted {
                plan.stray_mounted_campaign_vpks.push(path_str.clone());
            }
            if is_candidate {
                plan.deferred_selective_vpks.push(path_str);
            }
        }
    }

    plan
}

/// 根据 VPK 内部相对路径列表推断热插拔后需要刷新的引擎子系统（只读目录树，不解压正文）。
pub fn classify_vpk_entry_paths<'a>(
    paths: impl IntoIterator<Item = &'a str>,
) -> HotplugReloadHints {
    let mut hints = HotplugReloadHints::default();

    for raw in paths {
        let norm = raw.trim().replace('\\', "/").to_ascii_lowercase();
        if norm.is_empty() {
            continue;
        }
        if norm.starts_with("materials/") || norm.ends_with(".vmt") || norm.ends_with(".vtf") {
            hints.has_materials = true;
        }
        if norm.starts_with("sound/") || norm.ends_with(".wav") || norm.ends_with(".mp3") {
            hints.has_sounds = true;
        }
        if norm.starts_with("scripts/game_sounds")
            || norm.starts_with("scripts/level_sounds")
            || (norm.starts_with("maps/") && norm.ends_with("_level_sounds.txt"))
        {
            hints.has_soundscripts = true;
        }
        if norm == "addoninfo.txt" || norm.starts_with("missions/") || norm.starts_with("modes/") {
            hints.has_missions_or_modes = true;
        }
        if norm.starts_with("scripts/")
            || norm.starts_with("resource/")
            || norm.starts_with("particles/")
            || norm.starts_with("cfg/")
            || norm.starts_with("scenes/")
            || norm.starts_with("expressions/")
        {
            hints.has_scripts_or_hud = true;
        }
        if norm.starts_with("models/")
            || norm.ends_with(".mdl")
            || norm.ends_with(".vtx")
            || norm.ends_with(".vvd")
            || norm.ends_with(".phy")
        {
            hints.has_models = true;
        }
        if norm.starts_with("maps/") || norm.ends_with(".bsp") || norm.ends_with(".nav") {
            hints.has_maps = true;
        }
    }

    hints
}

/// 扫描单个磁盘 VPK 的目录树，返回热插拔子系统重载提示；Dummy 占位包自动视为空提示以避免无意义刷新。
pub fn inspect_vpk_reload_hints(path: &Path) -> Result<HotplugReloadHints, VpkReadError> {
    if matches!(inspect_dummy_vpk(path), DummyInspection::Dummy(_)) {
        return Ok(HotplugReloadHints::default());
    }
    let archive = parse_vpk(path)?;
    Ok(classify_vpk_entry_paths(
        archive.entries.keys().map(String::as_str),
    ))
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AddonListFile {
    pub entries: Vec<(String, bool)>,
}

impl AddonListFile {
    pub fn read(path: &Path) -> io::Result<Self> {
        Ok(Self::parse(
            Self::read_source(path)?.as_deref().unwrap_or_default(),
        ))
    }

    pub fn read_source(path: &Path) -> io::Result<Option<String>> {
        match fs::read_to_string(path) {
            Ok(content) => Ok(Some(content)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    }

    pub fn parse(content: &str) -> Self {
        let content = content.strip_prefix('\u{feff}').unwrap_or(content);
        let tokens = tokenize_addonlist_kv(content);
        let mut entries: Vec<(String, bool)> = Vec::new();
        let mut depth: usize = 0;
        let mut idx = 0usize;

        while idx < tokens.len() {
            match &tokens[idx] {
                KvListToken::OpenBrace => {
                    depth += 1;
                    idx += 1;
                }
                KvListToken::CloseBrace => {
                    if depth == 0 {
                        idx += 1;
                        continue;
                    }
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    idx += 1;
                }
                KvListToken::Atom(raw_key) => {
                    if depth == 0 {
                        idx += 1;
                        continue;
                    }
                    if depth > 1 {
                        idx += 1;
                        continue;
                    }
                    match tokens.get(idx + 1) {
                        Some(KvListToken::OpenBrace) => {
                            // Skip unexpected nested block under AddonList instead of flattening child pairs.
                            depth += 1;
                            idx += 2;
                        }
                        Some(KvListToken::Atom(raw_val)) => {
                            let key = normalize_addonlist_key(raw_key);
                            let enabled = raw_val.trim() != "0";
                            if !key.is_empty() {
                                if let Some(existing) = entries
                                    .iter_mut()
                                    .find(|(k, _)| k.eq_ignore_ascii_case(&key))
                                {
                                    existing.1 = enabled;
                                } else {
                                    entries.push((key, enabled));
                                }
                            }
                            idx += 2;
                        }
                        _ => {
                            idx += 1;
                        }
                    }
                }
            }
        }

        Self { entries }
    }

    pub fn serialize(&self) -> String {
        let mut out = String::from("\"AddonList\"\n{\n");
        for (key, enabled) in &self.entries {
            // `engine.dll!LoadAddonListFile` (+0x17E2E0) constructs `KeyValues("", 0, 0)` with
            // `m_bHasEscapeSequences = 0`, so L4D2 reads and writes single raw backslashes
            // (e.g. `"workshop\12345.vpk"`). Double-escaping `\` to `\\` breaks L4D2 key lookup.
            let sanitized = key.replace('"', "");
            let flag = if *enabled { "1" } else { "0" };
            out.push_str(&format!("\t\"{sanitized}\"\t\t\"{flag}\"\n"));
        }
        out.push_str("}\n");
        out
    }

    /// 按当前磁盘上实际存在的 `.vpk` 相对路径列表对账更新 `AddonList`（与 `engine.dll!UpdateAddonListFile` 一致）：
    /// - 保留既有顺序、原始大小写、非 `.vpk` 解包目录型模组状态，以及**既有未操作 `.vpk` 条目原有的 `"0"` / `"1"` 状态**
    ///   （绝不把玩家在游戏内手动禁用的 `"0"` 模组擅自改回 `"1"`）；
    /// - 仅对本次显式激活的 `activated_relative_vpks` 将既有 `"0"` 置为 `"1"`，新出现的 `.vpk` 追加在末尾并置 `"1"`；
    /// - 已不存在或已被重命名为 `.vpk.disabled` 的旧 `.vpk` 条目予以剔除。
    pub fn reconcile_vpks(
        &mut self,
        on_disk_relative_vpks: &[String],
        activated_relative_vpks: &[String],
    ) {
        let normalized_on_disk: Vec<String> = on_disk_relative_vpks
            .iter()
            .map(|p| normalize_addonlist_key(p))
            .filter(|p| !p.is_empty())
            .collect();
        let normalized_activated: Vec<String> = activated_relative_vpks
            .iter()
            .map(|p| normalize_addonlist_key(p))
            .filter(|p| !p.is_empty())
            .collect();

        self.entries.retain(|(existing_key, _)| {
            !existing_key.to_lowercase().ends_with(".vpk")
                || normalized_on_disk
                    .iter()
                    .any(|disk| disk.to_lowercase() == existing_key.to_lowercase())
        });

        for (existing_key, enabled) in &mut self.entries {
            if normalized_activated
                .iter()
                .any(|act| act.to_lowercase() == existing_key.to_lowercase())
            {
                *enabled = true;
            }
        }

        for disk_vpk in normalized_on_disk {
            if !self
                .entries
                .iter()
                .any(|(existing, _)| existing.to_lowercase() == disk_vpk.to_lowercase())
            {
                self.entries.push((disk_vpk, true));
            }
        }
    }

    pub fn reconcile_enabled_vpks(&mut self, on_disk_relative_vpks: &[String]) {
        self.reconcile_vpks(on_disk_relative_vpks, &[]);
    }

    pub fn sync_file(path: &Path, on_disk_relative_vpks: &[String]) -> io::Result<()> {
        Self::sync_file_selective(path, on_disk_relative_vpks, &[])
    }

    pub fn sync_file_selective(
        path: &Path,
        on_disk_relative_vpks: &[String],
        activated_relative_vpks: &[String],
    ) -> io::Result<()> {
        let mut list = Self::read(path)?;
        list.reconcile_vpks(on_disk_relative_vpks, activated_relative_vpks);
        list.write(path)
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        self.stage_write(path)?.persist(path)?;
        Ok(())
    }

    pub fn write_if_unchanged(&self, path: &Path, original: Option<&str>) -> io::Result<()> {
        let Some(original) = original else {
            self.stage_write(path)?.persist_noclobber(path)?;
            return Ok(());
        };
        #[cfg(windows)]
        {
            self.write_locked(path, original)
        }
        #[cfg(not(windows))]
        {
            let temporary = self.stage_write(path)?;
            if Self::read_source(path)?.as_deref() != Some(original) {
                return Err(io::Error::other(
                    "addonlist.txt changed during synchronization",
                ));
            }
            temporary.persist(path)?;
            Ok(())
        }
    }

    #[cfg(windows)]
    fn write_locked(&self, path: &Path, original: &str) -> io::Result<()> {
        use std::io::{Read, Seek, Write};
        use std::os::windows::fs::OpenOptionsExt;

        // Hold the same handle for validation and writing so the game cannot save
        // a checkbox or replace the file between the two operations.
        let mut file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(path)?;
        let mut current = String::new();
        file.read_to_string(&mut current)?;
        if current != original {
            return Err(io::Error::other(
                "addonlist.txt changed during synchronization",
            ));
        }
        let new_content = self.serialize();
        if new_content == current {
            return Ok(());
        }
        Self::write_with_recovery_copy(path, &current, &new_content, |content| {
            file.rewind()?;
            file.write_all(content.as_bytes())?;
            file.set_len(content.len() as u64)?;
            file.sync_all()
        })
    }

    #[cfg(windows)]
    fn write_with_recovery_copy(
        path: &Path,
        original: &str,
        updated: &str,
        mut write: impl FnMut(&str) -> io::Result<()>,
    ) -> io::Result<()> {
        use std::io::Write;

        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut backup = tempfile::Builder::new()
            .prefix("addonlist.txt.l4a-backup-")
            .tempfile_in(parent)?;
        backup.write_all(original.as_bytes())?;
        backup.as_file().sync_all()?;
        let (backup_file, backup_path) = backup.keep()?;
        drop(backup_file);

        let result = write(updated);
        if let Err(error) = &result {
            write(original).map_err(|restore_error| {
                io::Error::other(format!(
                    "addonlist.txt write failed ({error}) and restoring it failed ({restore_error}). The original is saved at {}",
                    backup_path.display()
            ))
            })?;
        }
        let _ = fs::remove_file(backup_path);
        result
    }

    fn stage_write(&self, path: &Path) -> io::Result<tempfile::NamedTempFile> {
        use std::io::Write;

        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        temporary.write_all(self.serialize().as_bytes())?;
        Ok(temporary)
    }
}

pub fn normalize_addonlist_key(raw: &str) -> String {
    let replaced = raw
        .trim()
        .trim_start_matches(['/', '\\'])
        .replace('/', "\\");
    let mut out = String::with_capacity(replaced.len());
    let mut prev_backslash = false;
    for ch in replaced.chars() {
        if ch == '\\' {
            if !prev_backslash {
                out.push('\\');
                prev_backslash = true;
            }
        } else {
            out.push(ch);
            prev_backslash = false;
        }
    }
    out
}

enum KvListToken {
    OpenBrace,
    CloseBrace,
    Atom(String),
}

fn tokenize_addonlist_kv(content: &str) -> Vec<KvListToken> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut in_unquoted = false;
    let mut chars = content.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                // `engine.dll!LoadAddonListFile` uses `KeyValues("", 0, 0)` (`m_bHasEscapeSequences = 0`),
                // so `\` is literal and `"` unconditionally closes the token.
                tokens.push(KvListToken::Atom(std::mem::take(&mut current)));
                in_quotes = false;
            } else {
                current.push(ch);
            }
            continue;
        }

        if ch == '/' && chars.peek() == Some(&'/') {
            if in_unquoted {
                tokens.push(KvListToken::Atom(std::mem::take(&mut current)));
                in_unquoted = false;
            }
            for c in chars.by_ref() {
                if c == '\n' {
                    break;
                }
            }
            continue;
        }

        if ch == '"' {
            if in_unquoted {
                tokens.push(KvListToken::Atom(std::mem::take(&mut current)));
                in_unquoted = false;
            }
            in_quotes = true;
        } else if ch == '{' {
            if in_unquoted {
                tokens.push(KvListToken::Atom(std::mem::take(&mut current)));
                in_unquoted = false;
            }
            tokens.push(KvListToken::OpenBrace);
        } else if ch == '}' {
            if in_unquoted {
                tokens.push(KvListToken::Atom(std::mem::take(&mut current)));
                in_unquoted = false;
            }
            tokens.push(KvListToken::CloseBrace);
        } else if ch.is_whitespace() {
            if in_unquoted {
                tokens.push(KvListToken::Atom(std::mem::take(&mut current)));
                in_unquoted = false;
            }
        } else {
            current.push(ch);
            in_unquoted = true;
        }
    }

    if in_quotes || in_unquoted {
        tokens.push(KvListToken::Atom(current));
    }

    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn addonlist_keeps_a_durable_backup_when_write_and_restore_fail() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("addonlist.txt");
        let original = "\"AddonList\"\n{\n\t\"skin.vpk\" \"0\"\n}\n";
        let updated = "\"AddonList\"\n{\n\t\"skin.vpk\" \"1\"\n}\n";
        fs::write(&path, original).unwrap();
        let backups = || {
            fs::read_dir(root.path())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| {
                    path.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with("addonlist.txt.l4a-backup-")
                })
                .collect::<Vec<_>>()
        };
        let error = AddonListFile::write_with_recovery_copy(&path, original, updated, |content| {
            let copies = backups();
            assert_eq!(copies.len(), 1);
            assert_eq!(fs::read_to_string(&copies[0]).unwrap(), original);
            fs::write(&path, &content[..10])?;
            Err(io::Error::other("injected write failure"))
        })
        .unwrap_err();
        let retained = backups();
        assert_eq!(retained.len(), 1);
        assert!(error
            .to_string()
            .contains(retained[0].to_string_lossy().as_ref()));
        assert_eq!(fs::read_to_string(&retained[0]).unwrap(), original);
        let partial = fs::read_to_string(&path).unwrap();
        assert_ne!(partial, original);

        AddonListFile::parse(updated)
            .write_if_unchanged(&path, Some(&partial))
            .unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            AddonListFile::parse(updated).serialize()
        );
        assert_eq!(backups(), retained);
    }

    #[cfg(windows)]
    #[test]
    fn checked_addonlist_write_defers_to_an_open_game_writer() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("addonlist.txt");
        let original = "\"AddonList\"\n{\n\t\"skin.vpk\" \"1\"\n}\n";
        let saved_by_game = "\"AddonList\"\n{\n\t\"skin.vpk\" \"0\"\n}\n";
        fs::write(&path, original).unwrap();
        let game_writer = fs::OpenOptions::new().write(true).open(&path).unwrap();
        let stale = AddonListFile::parse(original);

        let error = stale.write_if_unchanged(&path, Some(original)).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(32));
        fs::write(&path, saved_by_game).unwrap();
        drop(game_writer);

        assert!(stale.write_if_unchanged(&path, Some(original)).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), saved_by_game);
    }

    #[test]
    fn syncing_non_utf8_addonlist_preserves_the_original_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("addonlist.txt");
        let original =
            b"\"AddonList\"\n{\n\t\"accent\xe9.vpk\" \"0\"\n\t\"unchecked.vpk\" \"0\"\n}\n";
        fs::write(&path, original).unwrap();

        let result = AddonListFile::sync_file(&path, &["unchecked.vpk".to_string()]);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[test]
    fn classifies_vpk_entries_accurately() {
        let hints = classify_vpk_entry_paths([
            "addoninfo.txt",
            "materials/models/weapons/ak47.vmt",
            "sound/weapons/rifle/gunfire/rifle_fire_1.wav",
            "scripts/weapon_rifle.txt",
        ]);
        assert!(hints.has_missions_or_modes);
        assert!(hints.has_materials);
        assert!(hints.has_sounds);
        assert!(!hints.has_soundscripts);
        assert!(hints.has_scripts_or_hud);
        assert!(!hints.has_models);
        assert!(!hints.has_maps);

        let script_hints = classify_vpk_entry_paths(["scripts/game_sounds_weapons.txt"]);
        assert!(script_hints.has_soundscripts);
        assert!(!script_hints.has_sounds);

        let level_sound_hints = classify_vpk_entry_paths(["maps/ch01_jupiter_level_sounds.txt"]);
        assert!(level_sound_hints.has_soundscripts);
        assert!(level_sound_hints.has_maps);
    }

    #[test]
    fn addonlist_preserves_order_casing_and_unpacked_state_with_single_backslash_format() {
        // Mix real L4D2 single-backslash (`workshop\999.vpk`, disabled in-game as `"0"` and untouched),
        // legacy escaped (`workshop\\123456.vpk`, explicitly re-activated), trailing-backslash unpacked dir,
        // and both enabled + disabled unpacked addon folders.
        let raw = "\"AddonList\"\n{\n\t\"MyCustomSkin.vpk\"\t\t\"1\"\n\t\"OldDisabled.vpk\"\t\t\"1\"\n\t\"workshop\\\\123456.vpk\"\t\t\"0\"\n\t\"workshop\\999.vpk\"\t\t\"0\"\n\t\"unpacked_enabled\"\t\t\"1\"\n\t\"unpacked_disabled\"\t\t\"0\"\n\t\"trailing_slash_dir\\\"\t\t\"1\"\n}\n";
        let mut parsed = AddonListFile::parse(raw);
        parsed.reconcile_vpks(
            &[
                "mycustomskin.vpk".to_string(),
                "workshop/123456.vpk".to_string(),
                r"workshop\999.vpk".to_string(),
                "NewlyAdded.vpk".to_string(),
            ],
            &["workshop/123456.vpk".to_string()],
        );

        assert_eq!(
            parsed.entries,
            vec![
                ("MyCustomSkin.vpk".to_string(), true),
                (r"workshop\123456.vpk".to_string(), true),
                (r"workshop\999.vpk".to_string(), false),
                ("unpacked_enabled".to_string(), true),
                ("unpacked_disabled".to_string(), false),
                ("trailing_slash_dir\\".to_string(), true),
                ("NewlyAdded.vpk".to_string(), true),
            ]
        );

        let serialized = parsed.serialize();
        assert!(
            serialized.contains("\t\"workshop\\123456.vpk\"\t\t\"1\"\n"),
            "must write single raw backslash matching engine.dll KeyValues (m_bHasEscapeSequences = 0): {serialized}"
        );
        assert!(
            !serialized.contains(r"workshop\\"),
            "must never write double backslashes to addonlist.txt: {serialized}"
        );
        assert!(
            serialized.contains("\t\"unpacked_disabled\"\t\t\"0\"\n"),
            "must preserve disabled state of non-.vpk unpacked folders: {serialized}"
        );

        let round_trip = AddonListFile::parse(&serialized);
        assert_eq!(round_trip, parsed);

        let inline = AddonListFile::parse(
            "\"AddonList\" { \"a.vpk\" \"1\" \"nested\" { \"sub\" \"0\" } \"b.vpk\" \"0\" }",
        );
        assert_eq!(
            inline.entries,
            vec![("a.vpk".to_string(), true), ("b.vpk".to_string(), false)]
        );
    }

    #[test]
    fn official_valve_maps_table_is_strictly_sorted_and_recognized() {
        for pair in OFFICIAL_VALVE_MAPS.windows(2) {
            assert!(
                pair[0] < pair[1],
                "OFFICIAL_VALVE_MAPS must be strictly sorted for binary_search: {} >= {}",
                pair[0],
                pair[1]
            );
        }
        assert!(is_official_valve_map("c1m1_hotel"));
        assert!(is_official_valve_map("C14M2_LIGHTHOUSE"));
        assert!(is_official_valve_map("tutorial_standards"));
        assert!(!is_official_valve_map("yichang01"));
        assert!(!is_official_valve_map("l4d2_deathcraft_01_town"));
    }

    #[test]
    fn plan_in_game_mounts_blocks_foreign_campaigns_and_companion_packs_while_allowing_global_skins(
    ) {
        use crate::writer::{write_vpk, VpkFileToWrite};
        let dir = tempfile::tempdir().unwrap();

        // 1. Custom campaign VPK (`宜昌市`) bundling Nongfu Spring pain pills override
        let yichang_vpk = dir.path().join("yichang.vpk");
        write_vpk(
            &yichang_vpk,
            &[
                VpkFileToWrite {
                    ext: "txt".into(),
                    path: "".into(),
                    filename: "addoninfo".into(),
                    content: b"\"AddonInfo\"\n{\n  \"addontitle\" \"Yichang\"\n}\n".to_vec(),
                },
                VpkFileToWrite {
                    ext: "txt".into(),
                    path: "missions".into(),
                    filename: "yichangshi".into(),
                    content: b"\"mission\"\n{\n  \"Name\" \"Yichang\"\n  \"modes\" { \"coop\" { \"1\" { \"Map\" \"yichang01\" } } }\n}\n".to_vec(),
                },
                VpkFileToWrite {
                    ext: "mdl".into(),
                    path: "models/w_models/weapons".into(),
                    filename: "w_eq_painpills".into(),
                    content: b"IDST0_NONGFU".to_vec(),
                },
            ],
        )
        .unwrap();

        // 2. Multi-part campaign (`Last Breath`) where Part 1 has `missions/*.txt` and Part 2
        //    (`Last Breath Content`) has NO `missions/*.txt` or `.bsp`, only identical `addoninfo.txt`!
        let shared_lb_addoninfo =
            b"\"AddonInfo\"\n{\n  \"addontitle\" \"Last Breath\"\n  \"addonauthor\" \"jaiz\"\n}\n"
                .to_vec();
        let lb_part1 = dir.path().join("lastbreath_part1.vpk");
        write_vpk(
            &lb_part1,
            &[
                VpkFileToWrite {
                    ext: "txt".into(),
                    path: "".into(),
                    filename: "addoninfo".into(),
                    content: shared_lb_addoninfo.clone(),
                },
                VpkFileToWrite {
                    ext: "txt".into(),
                    path: "missions".into(),
                    filename: "lastbreath_missions".into(),
                    content: b"\"mission\"\n{\n  \"Name\" \"LastBreath\"\n  \"modes\" { \"coop\" { \"1\" { \"Map\" \"lb_m1\" } } }\n}\n".to_vec(),
                },
            ],
        )
        .unwrap();

        let lb_content = dir.path().join("lastbreath_content.vpk");
        write_vpk(
            &lb_content,
            &[
                VpkFileToWrite {
                    ext: "txt".into(),
                    path: "".into(),
                    filename: "addoninfo".into(),
                    content: shared_lb_addoninfo,
                },
                VpkFileToWrite {
                    ext: "mdl".into(),
                    path: "models/props".into(),
                    filename: "lb_prop".into(),
                    content: b"IDST0_LB".to_vec(),
                },
            ],
        )
        .unwrap();

        // 3. Normal global weapon/survivor model VPK (`eAddonType == 0`)
        let ak47_skin = dir.path().join("ak47_skin.vpk");
        write_vpk(
            &ak47_skin,
            &[
                VpkFileToWrite {
                    ext: "txt".into(),
                    path: "".into(),
                    filename: "addoninfo".into(),
                    content: b"\"AddonInfo\"\n{\n  \"addontitle\" \"AK47 Skin\"\n}\n".to_vec(),
                },
                VpkFileToWrite {
                    ext: "mdl".into(),
                    path: "models/weapons".into(),
                    filename: "v_rifle_ak47".into(),
                    content: b"IDST0_AK".to_vec(),
                },
            ],
        )
        .unwrap();

        let all_enabled = vec![
            yichang_vpk.to_string_lossy().into_owned(),
            lb_part1.to_string_lossy().into_owned(),
            lb_content.to_string_lossy().into_owned(),
            ak47_skin.to_string_lossy().into_owned(),
        ];

        let scopes = inspect_hotplug_vpk_scopes(&all_enabled, &all_enabled);
        assert_eq!(
            scopes[1].scope,
            HotplugVpkScope::Selective {
                maps: vec!["lb_m1".into()]
            }
        );
        assert_eq!(scopes[2].scope, scopes[1].scope);
        assert_eq!(scopes[3].scope, HotplugVpkScope::Global);

        // On official map `c2m1_highway`: ONLY `ak47_skin.vpk` mounts; all campaigns & companion packs defer!
        let plan_official =
            plan_in_game_vpk_mounts(&all_enabled, &all_enabled, &[], "c2m1_highway", false);
        assert_eq!(
            plan_official.mount_vpks,
            vec![ak47_skin.to_string_lossy().into_owned()]
        );
        assert_eq!(plan_official.deferred_selective_vpks.len(), 3);

        // On custom map `lb_m1`: `ak47_skin` + `lb_part1` + companion `lb_content` mount; `yichang` defers!
        let plan_lb = plan_in_game_vpk_mounts(&all_enabled, &all_enabled, &[], "lb_m1", false);
        assert_eq!(
            plan_lb.mount_vpks,
            vec![
                lb_part1.to_string_lossy().into_owned(),
                lb_content.to_string_lossy().into_owned(),
                ak47_skin.to_string_lossy().into_owned(),
            ]
        );
        assert_eq!(
            plan_lb.deferred_selective_vpks,
            vec![yichang_vpk.to_string_lossy().into_owned()]
        );

        // With `evict_stray_campaigns = true` on `c2m1_highway`, an accidentally mounted `yichang.vpk` is evicted!
        let plan_evict = plan_in_game_vpk_mounts(
            &all_enabled,
            &all_enabled,
            std::slice::from_ref(&all_enabled[0]),
            "c2m1_highway",
            true,
        );
        assert_eq!(
            plan_evict.mount_vpks,
            vec![ak47_skin.to_string_lossy().into_owned()]
        );
        assert_eq!(
            plan_evict.stray_mounted_campaign_vpks,
            vec![yichang_vpk.to_string_lossy().into_owned()]
        );

        // Under default Versus (`server_vanilla_mode: true`) on official map `c2m1_highway`:
        // ALL third-party addons (including global `ak47_skin.vpk`) are blocked, and any previously
        // mounted global skin is scheduled for eviction (`restricted_mounted_vpks`)!
        let ak47_str = ak47_skin.to_string_lossy().into_owned();
        let plan_versus_official = plan_in_game_vpk_mounts_with_policy(
            &all_enabled,
            &all_enabled,
            std::slice::from_ref(&ak47_str),
            "c2m1_highway",
            false,
            ServerAddonPolicy {
                server_vanilla_mode: true,
                sv_pure_level: 0,
            },
        );
        assert!(plan_versus_official.mount_vpks.is_empty());
        assert_eq!(
            plan_versus_official.deferred_server_restricted_vpks,
            vec![ak47_str.clone()]
        );
        assert_eq!(
            plan_versus_official.restricted_mounted_vpks,
            vec![ak47_str.clone()]
        );

        // Under default Versus (`server_vanilla_mode: true`) on custom campaign map `lb_m1`:
        // Active campaign (`lb_part1` + companion `lb_content`) stays allowed per `addonconfig.cfg`,
        // while global replacement `ak47_skin` is still blocked!
        let plan_versus_custom_map = plan_in_game_vpk_mounts_with_policy(
            &all_enabled,
            &all_enabled,
            &[],
            "lb_m1",
            false,
            ServerAddonPolicy {
                server_vanilla_mode: true,
                sv_pure_level: 0,
            },
        );
        assert_eq!(
            plan_versus_custom_map.mount_vpks,
            vec![
                lb_part1.to_string_lossy().into_owned(),
                lb_content.to_string_lossy().into_owned(),
            ]
        );
        assert_eq!(
            plan_versus_custom_map.deferred_server_restricted_vpks,
            vec![ak47_str.clone()]
        );

        // Under `sv_pure 2` even with incremental empty `candidates`, already-mounted `ak47_skin` is evicted!
        let plan_sv_pure_2 = plan_in_game_vpk_mounts_with_policy(
            &[],
            &all_enabled,
            std::slice::from_ref(&ak47_str),
            "c1m1_hotel",
            false,
            ServerAddonPolicy {
                server_vanilla_mode: false,
                sv_pure_level: 2,
            },
        );
        assert!(plan_sv_pure_2.mount_vpks.is_empty());
        assert_eq!(plan_sv_pure_2.restricted_mounted_vpks, vec![ak47_str]);

        let mounted_with_active_tail = vec![
            all_enabled[1].clone(),
            r"G:\L4D2\left4dead2\pak01_dir.vpk".into(),
            all_enabled[2].clone(),
        ];
        let plan_active_tail = plan_in_game_vpk_mounts_with_policy(
            &[],
            &all_enabled,
            &mounted_with_active_tail,
            "lb_m1",
            false,
            ServerAddonPolicy {
                sv_pure_level: 2,
                ..Default::default()
            },
        );
        assert!(plan_active_tail.restricted_mounted_vpks.is_empty());
        assert!(plan_active_tail.mount_vpks.is_empty());

        // Singleplayer / local server (`sv.IsActive() != 0`): `ShouldLoadAddons` mounts inactive
        // campaigns at `PATH_ADD_TO_TAIL` *behind* `pak01_dir.vpk`. Planning with `evict_stray_campaigns = true`
        // must NOT treat tail-mounted `yichang.vpk` as an active head mount nor evict its mission list!
        let singleplayer_m_vpks = vec![
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\update\pak01_dir.vpk".to_string(),
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\pak01_dir.vpk".to_string(),
            yichang_vpk.to_string_lossy().into_owned(),
        ];
        let plan_sp_tail = plan_in_game_vpk_mounts(
            &all_enabled,
            &all_enabled,
            &singleplayer_m_vpks,
            "c2m1_highway",
            true,
        );
        assert_eq!(
            plan_sp_tail.mount_vpks,
            vec![ak47_skin.to_string_lossy().into_owned()]
        );
        // During LoadingMap (`current_map == ""`), foreign campaigns & companion packs MUST still be deferred!
        let plan_loading_unknown_map =
            plan_in_game_vpk_mounts(&all_enabled, &all_enabled, &[], "", false);
        assert_eq!(
            plan_loading_unknown_map.mount_vpks,
            vec![ak47_skin.to_string_lossy().into_owned()],
            "empty current_map during LoadingMap grace window must not force-mount foreign campaigns at HEAD"
        );
        assert_eq!(plan_loading_unknown_map.deferred_selective_vpks.len(), 3);

        // Active custom map ownership check: true for `lb_part1` and companion `lb_content` on `lb_m1`,
        // false on official maps and unrelated campaigns!
        assert!(vpk_backs_active_custom_map(
            &lb_part1,
            &all_enabled,
            "lb_m1"
        ));
        assert!(vpk_backs_active_custom_map(
            &lb_content,
            &all_enabled,
            "lb_m1"
        ));
        assert!(!vpk_backs_active_custom_map(
            &yichang_vpk,
            &all_enabled,
            "lb_m1"
        ));
        assert!(!vpk_backs_active_custom_map(
            &lb_part1,
            &all_enabled,
            "c1m1_hotel"
        ));
    }
}
