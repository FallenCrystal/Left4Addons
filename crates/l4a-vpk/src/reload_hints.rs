use crate::dummy::{inspect_dummy_vpk, DummyInspection};
use crate::reader::{parse_vpk, VpkReadError};
use l4a_protocol::HotplugReloadHints;
use std::path::Path;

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
}
