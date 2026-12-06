use crate::dummy::{inspect_dummy_vpk, DummyInspection};
use crate::reader::{parse_vpk, VpkReadError};
use l4a_protocol::HotplugReloadHints;
use std::fs;
use std::io;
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
}
