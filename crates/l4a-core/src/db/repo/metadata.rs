use l4a_protocol::{
    AddonDirType, AddonId, AddonSummary, InstallState, MapEntry, WorkshopDependency, WorkshopId,
    WorkshopItemStatus,
};
use std::collections::BTreeMap;

pub use l4a_protocol::sqlite::{
    parse_json_enum as parse_enum, serialize_json_enum as serialize_enum,
};

pub(crate) fn addon_title_from_info(addon_info: &BTreeMap<String, String>) -> Option<String> {
    clean_addon_title(addon_info.get("addontitle").map(String::as_str))
}

pub(crate) fn addon_author_from_info(addon_info: &BTreeMap<String, String>) -> Option<String> {
    clean_author_name(
        addon_info
            .get("addonauthor")
            .or_else(|| addon_info.get("author"))
            .map(String::as_str),
    )
}

pub(crate) fn addon_version_from_info(addon_info: &BTreeMap<String, String>) -> Option<String> {
    addon_info
        .get("addonversion")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(crate) struct InstalledAddonSummaryInput<'a> {
    pub id: AddonId,
    pub workshop_id: Option<WorkshopId>,
    pub workshop_title: Option<String>,
    pub fallback_title: String,
    pub author_override: Option<String>,
    pub author_fallback: Option<String>,
    pub primary_dir: AddonDirType,
    pub enabled: bool,
    pub current_file_name: Option<String>,
    pub current_path: String,
    pub file_size: u64,
    pub local_cover: Option<String>,
    pub remote_cover: Option<String>,
    pub workshop_tags: &'a [String],
    pub dependencies: Vec<WorkshopDependency>,
    pub has_dummy_bypass: bool,
    pub remote_status: WorkshopItemStatus,
    pub local_time_updated: Option<i64>,
    pub remote_time_updated: Option<i64>,
    pub update_available: bool,
    pub meta: l4a_vpk::AddonMetadata,
}

pub(crate) fn assemble_installed_addon_summary(
    input: InstalledAddonSummaryInput<'_>,
) -> AddonSummary {
    let addon_title = addon_title_from_info(&input.meta.addon_info);
    let title = input
        .workshop_title
        .clone()
        .or_else(|| addon_title.clone())
        .unwrap_or(input.fallback_title);
    let author = input
        .author_override
        .or_else(|| addon_author_from_info(&input.meta.addon_info))
        .or(input.author_fallback);
    let version = addon_version_from_info(&input.meta.addon_info);
    let categories = merge_categories(
        &[],
        &input.meta.addon_info,
        &input.meta.maps,
        input.workshop_tags,
        &input.meta.content_tags,
    );
    let cover_image = input.remote_cover.or_else(|| input.local_cover.clone());

    AddonSummary {
        id: input.id,
        workshop_id: input.workshop_id,
        title,
        addon_title,
        workshop_title: input.workshop_title,
        author,
        version,
        install_state: InstallState::Installed,
        primary_dir: Some(input.primary_dir),
        enabled: input.enabled,
        current_file_name: input.current_file_name,
        current_path: Some(input.current_path),
        content_hash: Some(input.meta.content_hash),
        file_size: input.file_size,
        files_count: input.meta.files_count,
        cover_image,
        local_cover_image: input.local_cover,
        categories,
        content_tags: input.meta.content_tags,
        maps: input.meta.maps,
        dependencies: input.dependencies,
        has_dummy_bypass: input.has_dummy_bypass,
        remote_status: input.remote_status,
        local_time_updated: input.local_time_updated,
        remote_time_updated: input.remote_time_updated,
        update_available: input.update_available,
        addon_info: input.meta.addon_info,
    }
}

pub fn clean_addon_title(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "addon"
            | "addon_title"
            | "addontitle"
            | "my addon"
            | "my add-on"
            | "my first addon"
            | "my first add-on"
            | "untitled"
            | "none"
            | "n/a"
    ) {
        return None;
    }
    if let Some(rest) = lower.strip_prefix("workshop #") {
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
    }
    Some(trimmed.to_string())
}

pub fn clean_workshop_title(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("workshop #") {
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
    }
    Some(trimmed.to_string())
}

pub fn clean_author_name(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    if matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "author_name" | "addonauthor" | "unknown" | "unknown author" | "none" | "n/a"
    ) {
        return None;
    }
    Some(trimmed.to_string())
}

pub fn derive_categories_from_info(addon_info: &BTreeMap<String, String>) -> Vec<String> {
    let flag = |keys: &[&str]| -> bool {
        keys.iter().any(|k| {
            addon_info
                .get(&k.to_ascii_lowercase())
                .is_some_and(|v| v.trim() == "1" || v.eq_ignore_ascii_case("true"))
        })
    };
    let mut cats = Vec::new();
    if flag(&["addoncontent_campaign"]) {
        cats.push("Campaign".into());
    }
    if flag(&["addoncontent_map"]) {
        cats.push("Map".into());
    }
    if flag(&["addoncontent_survivor"]) {
        cats.push("Survivor".into());
    }
    if flag(&[
        "addoncontent_weaponmodel",
        "content_weaponmodel",
        "content_weapon",
    ]) {
        cats.push("Weapon".into());
    }
    if flag(&["addoncontent_skin"]) {
        cats.push("Skin".into());
    }
    if flag(&["addoncontent_script"]) {
        cats.push("Script".into());
    }
    if flag(&["addoncontent_music", "addoncontent_sound"]) {
        cats.push("Audio".into());
    }
    if flag(&["addoncontent_bossinfected", "addoncontent_commoninfected"]) {
        cats.push("Infected".into());
    }
    if flag(&["addoncontent_ui"]) {
        cats.push("UI".into());
    }
    cats
}

fn push_categories_from_content_tags(content_tags: &[String], mut push: impl FnMut(&str)) {
    let has_world_or_entity = content_tags.iter().any(|tag| {
        tag.starts_with("survivor:")
            || tag.starts_with("infected:")
            || tag.starts_with("weapon:")
            || tag.starts_with("item:")
            || matches!(
                tag.as_str(),
                "content:campaign"
                    | "content:map"
                    | "content:prop"
                    | "content:model"
                    | "content:texture"
                    | "content:skybox"
            )
    });
    let has_audio = content_tags
        .iter()
        .any(|t| matches!(t.as_str(), "content:sound" | "content:music"));
    for tag in content_tags {
        if tag.starts_with("survivor:") {
            push("Survivor");
        } else if tag.starts_with("infected:") {
            push("Infected");
        } else if tag.starts_with("weapon:") {
            push("Weapon");
        } else {
            match tag.as_str() {
                "content:campaign" => push("Campaign"),
                "content:map" => push("Map"),
                "content:sound" | "content:music" => push("Audio"),
                "content:vscript" | "content:script" | "content:mutation" => push("Script"),
                "content:ui" if !has_world_or_entity => push("UI"),
                "content:font" | "content:video" if !has_world_or_entity && !has_audio => {
                    push("UI")
                }
                "content:texture" | "content:decal" | "content:skybox" | "content:flashlight" => {
                    push("Skin")
                }
                _ => {}
            }
        }
    }
}

pub fn merge_categories(
    existing: &[String],
    addon_info: &BTreeMap<String, String>,
    maps: &[MapEntry],
    workshop_tags: &[String],
    content_tags: &[String],
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push_unique = |cat: &str| {
        if !out.iter().any(|c| c == cat) {
            out.push(cat.to_string());
        }
    };

    for cat in existing {
        if !cat.trim().is_empty() {
            push_unique(cat.trim());
        }
    }
    for cat in derive_categories_from_info(addon_info) {
        push_unique(&cat);
    }
    if !maps.is_empty() {
        if maps.len() >= 2 {
            push_unique("Campaign");
        }
        push_unique("Map");
    }
    push_categories_from_content_tags(content_tags, &mut push_unique);
    for raw_tag in workshop_tags {
        let lower = raw_tag.trim().to_ascii_lowercase();
        match lower.as_str() {
            "campaigns" | "campaign" => push_unique("Campaign"),
            "maps" | "map" => push_unique("Map"),
            "survivors" | "survivor" => push_unique("Survivor"),
            "weapons" | "weapon" => push_unique("Weapon"),
            "skins" | "skin" => push_unique("Skin"),
            "scripts" | "script" => push_unique("Script"),
            "sounds" | "sound" | "music" | "audio" => push_unique("Audio"),
            "infected" | "common infected" | "special infected" | "tank" | "witch" | "hunter"
            | "boomer" | "smoker" | "charger" | "jockey" | "spitter" => push_unique("Infected"),
            "ui" | "hud" => push_unique("UI"),
            _ => {}
        }
    }
    out
}

pub fn is_remote_image_url(raw: &str) -> bool {
    let bytes = raw.trim().as_bytes();
    bytes
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"http://"))
        || bytes
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"https://"))
        || bytes.starts_with(b"//")
}

pub fn normalize_valid_remote_cover_url(raw: &str) -> Option<String> {
    let normalized = crate::workshop::normalize_workshop_url(raw)?;
    let parsed = url::Url::parse(&normalized).ok()?;
    if matches!(parsed.scheme(), "http" | "https")
        && parsed.host_str().is_some()
        && parsed.username().is_empty()
        && parsed.password().is_none()
    {
        Some(parsed.into())
    } else {
        None
    }
}

pub fn is_valid_local_cover_key(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('.') || trimmed.contains("..") {
        return false;
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return false;
    }
    matches!(
        trimmed.rsplit_once('.').map(|(_, ext)| ext),
        Some("jpg" | "jpeg" | "png" | "webp")
    )
}

pub(super) fn local_cover_for_db(addon: &AddonSummary) -> Option<&str> {
    addon
        .local_cover_image
        .as_deref()
        .map(str::trim)
        .filter(|c| is_valid_local_cover_key(c))
        .or_else(|| {
            addon
                .cover_image
                .as_deref()
                .map(str::trim)
                .filter(|c| is_valid_local_cover_key(c))
        })
}
