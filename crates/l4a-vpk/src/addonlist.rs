use crate::dummy::{inspect_dummy_vpk, DummyInspection};
use crate::kv::parse_key_values;
use crate::metadata::{decode_vpk_text, extract_mission_info_from_kv};
use crate::reader::{parse_vpk, read_vpk_entry, VpkReadError};
use l4a_protocol::HotplugReloadHints;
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
            if let Ok(bytes) = read_vpk_entry(&mut archive.file, entry) {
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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InGameVpkMountPlan {
    /// VPKs eligible to be mounted in `m_VPKFiles` for the currently active map.
    pub mount_vpks: Vec<String>,
    /// Enabled campaign/mode VPKs intentionally left unmounted in the current map so bundled
    /// campaign-scoped asset overrides (such as custom pain pills/weapons) do not leak across maps.
    pub deferred_selective_vpks: Vec<String>,
    /// Currently mounted pure campaign/BSP VPKs belonging to a *different* campaign (populated when
    /// `evict_stray_campaigns == true` during manual full resync to heal polluted sessions).
    pub stray_mounted_campaign_vpks: Vec<String>,
}

fn same_vpk_path(a: &str, b: &str) -> bool {
    a.replace('/', "\\")
        .eq_ignore_ascii_case(&b.replace('/', "\\"))
}

/// Filters candidate in-game `mount_vpks` according to `engine.dll!ShouldLoadAddons`'s selective
/// campaign/mode rules:
/// - Global addons (`!has_missions && !has_modes && !has_bsp_maps` and not a multi-part campaign
///   companion sharing `addoninfo.txt` CRC with an enabled mission VPK) ALWAYS mount in every map.
/// - Selective campaign/companion/mode/BSP VPKs only mount if `current_map` is a custom map belonging
///   to that campaign (or if `ShouldLoadAddons` already mounted a mode/campaign VPK for this session
///   and `evict_stray_campaigns` is `false`).
pub fn plan_in_game_vpk_mounts(
    candidates: &[String],
    all_enabled_vpks: &[String],
    already_mounted_vpks: &[String],
    current_map: &str,
    evict_stray_campaigns: bool,
) -> InGameVpkMountPlan {
    let map_norm = current_map.trim().to_ascii_lowercase();
    if map_norm.is_empty() {
        return InGameVpkMountPlan {
            mount_vpks: candidates.to_vec(),
            ..Default::default()
        };
    }

    let mut inspected: Vec<(String, Option<VpkMountScope>, bool)> =
        Vec::with_capacity(candidates.len());
    let mut candidate_companion_crcs: HashSet<u32> = HashSet::new();

    for path_str in candidates {
        let is_mounted = already_mounted_vpks
            .iter()
            .any(|m| same_vpk_path(m, path_str));
        if is_mounted && !evict_stray_campaigns {
            inspected.push((path_str.clone(), None, true));
            continue;
        }
        let scope = inspect_vpk_mount_scope(Path::new(path_str)).ok();
        if let Some(ref sc) = scope {
            if !sc.has_missions && !sc.has_modes && !sc.has_bsp_maps {
                if let Some(crc) = sc.addoninfo_crc {
                    candidate_companion_crcs.insert(crc);
                }
            }
        }
        inspected.push((path_str.clone(), scope, is_mounted));
    }

    // Lazily resolve multi-part companion CRCs (`engine.dll` `+0x17D486`) only when needed.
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
            if mission_keys.is_empty() {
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
                    if let Ok(bytes) = read_vpk_entry(&mut archive.file, entry) {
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

    let official_map = is_official_valve_map(&map_norm);
    let mut plan = InGameVpkMountPlan::default();

    for (path_str, maybe_scope, is_mounted) in inspected {
        let Some(scope) = maybe_scope else {
            // Already mounted and `evict_stray_campaigns == false`.
            plan.mount_vpks.push(path_str);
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
            // Normal global addon (`eAddonType == 0`): mount in all maps.
            plan.mount_vpks.push(path_str);
            continue;
        }

        let matches_custom_map = !official_map
            && (scope.custom_map_codes.iter().any(|c| c == &map_norm)
                || companion_maps.is_some_and(|codes| codes.iter().any(|c| c == &map_norm)));

        if scope.has_modes {
            // Mutation mode VPK (`eAddonType == 2`): preserve if `ShouldLoadAddons` mounted it for
            // the current game mode, or if playing a custom map explicitly bundled with it.
            if is_mounted || matches_custom_map {
                plan.mount_vpks.push(path_str);
            } else {
                plan.deferred_selective_vpks.push(path_str);
            }
            continue;
        }

        // Pure campaign / companion / BSP VPK (`eAddonType == 1`):
        let has_known_custom_maps = !scope.custom_map_codes.is_empty()
            || companion_maps.is_some_and(|codes| !codes.is_empty());

        if matches_custom_map || (is_mounted && !official_map && !has_known_custom_maps) {
            plan.mount_vpks.push(path_str);
        } else {
            if is_mounted && evict_stray_campaigns {
                plan.stray_mounted_campaign_vpks.push(path_str.clone());
            }
            plan.deferred_selective_vpks.push(path_str);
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
    pub fn parse(content: &str) -> Self {
        let mut entries: Vec<(String, bool)> = Vec::new();
        let mut in_body = false;

        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            if line == "{" {
                in_body = true;
                continue;
            }
            if line == "}" {
                if in_body {
                    break;
                }
                continue;
            }
            let tokens = parse_quoted_tokens(line);
            if !in_body {
                if tokens
                    .first()
                    .is_some_and(|t| t.eq_ignore_ascii_case("AddonList"))
                    && line.contains('{')
                {
                    in_body = true;
                }
                continue;
            }
            if tokens.len() >= 2 {
                let key = normalize_addonlist_key(&tokens[0]);
                let enabled = tokens[1].trim() != "0";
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
            }
        }

        Self { entries }
    }

    pub fn serialize(&self) -> String {
        let mut out = String::from("\"AddonList\"\n{\n");
        for (key, enabled) in &self.entries {
            let escaped = key.replace('\\', "\\\\").replace('"', "\\\"");
            let flag = if *enabled { "1" } else { "0" };
            out.push_str(&format!("\t\"{escaped}\"\t\t\"{flag}\"\n"));
        }
        out.push_str("}\n");
        out
    }

    /// 按当前磁盘上实际启用的相对 VPK 列表（如 `my_mod.vpk`、`workshop\12345.vpk`）对账更新 `AddonList`：
    /// - 保留既有顺序与原始大小写；
    /// - 新出现的启用 `.vpk` 追加在末尾并置为 `"1"`；
    /// - 已不存在或已被重命名为 `.vpk.disabled` 的旧 `.vpk` 条目予以剔除（与 `engine.dll!UpdateAddonListFile` 行为一致）。
    pub fn reconcile_enabled_vpks(&mut self, enabled_relative_vpks: &[String]) {
        let normalized_active: Vec<String> = enabled_relative_vpks
            .iter()
            .map(|p| normalize_addonlist_key(p))
            .filter(|p| !p.is_empty())
            .collect();

        self.entries.retain(|(existing_key, _)| {
            !existing_key.to_ascii_lowercase().ends_with(".vpk")
                || normalized_active
                    .iter()
                    .any(|active| active.eq_ignore_ascii_case(existing_key))
        });

        for (_, enabled) in &mut self.entries {
            *enabled = true;
        }

        for active in normalized_active {
            if !self
                .entries
                .iter()
                .any(|(existing, _)| existing.eq_ignore_ascii_case(&active))
            {
                self.entries.push((active, true));
            }
        }
    }

    pub fn sync_file(path: &Path, enabled_relative_vpks: &[String]) -> io::Result<()> {
        let existing = if path.is_file() {
            fs::read_to_string(path).unwrap_or_default()
        } else {
            String::new()
        };
        let mut list = Self::parse(&existing);
        list.reconcile_enabled_vpks(enabled_relative_vpks);
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let tmp_path = path.with_extension("txt.l4a-tmp");
        fs::write(&tmp_path, list.serialize())?;
        if let Err(err) = fs::rename(&tmp_path, path) {
            if path.exists() {
                let _ = fs::remove_file(path);
                fs::rename(&tmp_path, path)?;
            } else {
                let _ = fs::remove_file(&tmp_path);
                return Err(err);
            }
        }
        Ok(())
    }
}

pub fn normalize_addonlist_key(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['/', '\\'])
        .replace('/', "\\")
}

fn parse_quoted_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();

    while let Some(ch) = chars.next() {
        if !in_quotes && ch == '/' && chars.peek() == Some(&'/') {
            break;
        }
        if ch == '"' {
            if in_quotes {
                tokens.push(std::mem::take(&mut current));
                in_quotes = false;
            } else {
                in_quotes = true;
            }
        } else if in_quotes {
            if ch == '\\' {
                if let Some(&next) = chars.peek() {
                    if next == '\\' || next == '"' {
                        current.push(next);
                        chars.next();
                        continue;
                    }
                }
            }
            current.push(ch);
        }
    }

    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(hints.has_scripts_or_hud);
        assert!(!hints.has_models);
        assert!(!hints.has_maps);
    }

    #[test]
    fn addonlist_preserves_order_and_casing_while_pruning_disabled() {
        let raw = "\"AddonList\"\n{\n\t\"MyCustomSkin.vpk\"\t\t\"1\"\n\t\"OldDisabled.vpk\"\t\t\"1\"\n\t\"workshop\\\\123456.vpk\"\t\t\"0\"\n\t\"unpacked_folder\"\t\t\"1\"\n}\n";
        let mut parsed = AddonListFile::parse(raw);
        parsed.reconcile_enabled_vpks(&[
            "mycustomskin.vpk".to_string(),
            "workshop/123456.vpk".to_string(),
            "NewlyAdded.vpk".to_string(),
        ]);

        assert_eq!(
            parsed.entries,
            vec![
                ("MyCustomSkin.vpk".to_string(), true),
                (r"workshop\123456.vpk".to_string(), true),
                ("unpacked_folder".to_string(), true),
                ("NewlyAdded.vpk".to_string(), true),
            ]
        );

        let round_trip = AddonListFile::parse(&parsed.serialize());
        assert_eq!(round_trip, parsed);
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
    }
}
