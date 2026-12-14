use crate::ops::strip_vpk_stem;
use l4a_protocol::{AddonSummary, FilterEvaluationTarget};
use sha2::{Digest, Sha256};

pub fn collect_addon_image_sources(addon: &AddonSummary) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    let mut push_unique = |val: Option<&str>| {
        if let Some(trimmed) = val.map(str::trim).filter(|s| !s.is_empty()) {
            if !urls.iter().any(|u| u == trimmed) {
                urls.push(trimmed.to_string());
            }
        }
    };

    let primary = addon
        .cover_image
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            addon
                .local_cover_image
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    push_unique(primary);
    for map in &addon.maps {
        push_unique(map.image_path.as_deref());
    }
    push_unique(addon.local_cover_image.as_deref());
    urls
}

fn addon_filter_title(addon: &AddonSummary) -> String {
    let file_stem = addon
        .current_file_name
        .as_deref()
        .map(|name| strip_vpk_stem(name.trim()));
    let mut titles = Vec::new();
    for title in [
        addon.workshop_title.as_deref(),
        addon.addon_title.as_deref(),
        Some(addon.title.as_str()),
        file_stem,
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|title| !title.is_empty())
    {
        if !titles.contains(&title) {
            titles.push(title);
        }
    }
    titles.join("\n")
}

pub fn build_addon_filter_target(addon: &AddonSummary) -> FilterEvaluationTarget {
    let image_sources = collect_addon_image_sources(addon);
    let title = addon_filter_title(addon);
    let description = addon
        .addon_info
        .get("addondescription")
        .or_else(|| addon.addon_info.get("description"))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let revision_hint = build_addon_revision_hint(addon);

    FilterEvaluationTarget {
        target_key: format!("addon:{}", addon.id.as_str()),
        addon_id: Some(addon.id.clone()),
        workshop_id: addon.workshop_id,
        title,
        description,
        tags: addon.categories.clone(),
        image_sources,
        revision_hint: Some(revision_hint),
        bypass_cache: false,
    }
}

pub fn build_addon_revision_hint(addon: &AddonSummary) -> String {
    let image_sources = collect_addon_image_sources(addon);
    let title = addon_filter_title(addon);
    let description = addon
        .addon_info
        .get("addondescription")
        .or_else(|| addon.addon_info.get("description"))
        .map(|s| s.trim())
        .unwrap_or("");
    format!(
        "v2:{}:{}:{}:{}:{}:{}:{}",
        addon.content_hash.as_deref().unwrap_or(""),
        addon.local_time_updated.unwrap_or(0),
        addon.remote_time_updated.unwrap_or(0),
        l4a_protocol::fnv1a_hex(title.as_bytes()),
        l4a_protocol::fnv1a_hex(description.as_bytes()),
        addon.categories.join(","),
        image_sources.join("|")
    )
}

pub fn compute_addon_state_sig(addon: &AddonSummary) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"l4a-addon-state-v1\0");
    hasher.update(addon.id.as_str().as_bytes());
    hasher.update(b"\0");
    if let Some(wid) = addon.workshop_id {
        hasher.update(wid.as_u64().to_le_bytes());
    }
    hasher.update(b"\0");
    hasher.update(
        serde_json::to_string(&addon.install_state)
            .unwrap_or_default()
            .as_bytes(),
    );
    hasher.update(b"\0");
    hasher.update(addon.content_hash.as_deref().unwrap_or("").as_bytes());
    hasher.update(b"\0");
    hasher.update(addon.file_size.to_le_bytes());
    hasher.update(addon.local_time_updated.unwrap_or(-1).to_le_bytes());
    hasher.update(addon.remote_time_updated.unwrap_or(-1).to_le_bytes());
    hasher.update(addon.title.as_bytes());
    hasher.update(b"\0");
    hasher.update(addon.current_file_name.as_deref().unwrap_or("").as_bytes());
    hasher.update(b"\0");
    hasher.update(addon.addon_title.as_deref().unwrap_or("").as_bytes());
    hasher.update(b"\0");
    hasher.update(addon.workshop_title.as_deref().unwrap_or("").as_bytes());
    hasher.update(b"\0");
    let desc = addon
        .addon_info
        .get("addondescription")
        .or_else(|| addon.addon_info.get("description"))
        .map(String::as_str)
        .unwrap_or("");
    hasher.update(desc.as_bytes());
    hasher.update(b"\0");
    for cat in &addon.categories {
        hasher.update(cat.as_bytes());
        hasher.update(b"\x1f");
    }
    hasher.update(b"\0");
    hasher.update(addon.cover_image.as_deref().unwrap_or("").as_bytes());
    hasher.update(b"\0");
    hasher.update(addon.local_cover_image.as_deref().unwrap_or("").as_bytes());
    hasher.update(b"\0");
    for map in &addon.maps {
        hasher.update(map.code.as_bytes());
        hasher.update(b"\x1e");
        hasher.update(map.name.as_bytes());
        hasher.update(b"\x1e");
        hasher.update(map.image_path.as_deref().unwrap_or("").as_bytes());
        hasher.update(b"\x1e");
        hasher.update(map.image_hint.as_deref().unwrap_or("").as_bytes());
        hasher.update(b"\x1f");
    }

    hex::encode(hasher.finalize())
}

pub(super) fn target_is_stale_for_addon(
    target: &FilterEvaluationTarget,
    addon: &AddonSummary,
) -> bool {
    if let Some(ref hint) = target.revision_hint {
        if hint.starts_with("v2:") {
            return hint != &build_addon_revision_hint(addon);
        }
        if target.target_key.starts_with("addon:") {
            if let (Some((hint_hash, _)), Some(ref current_hash)) =
                (hint.split_once(':'), &addon.content_hash)
            {
                if !hint_hash.is_empty() && hint_hash != current_hash {
                    return true;
                }
            }
        }
    }
    false
}

pub(super) fn indexed_image_sources(
    target: &FilterEvaluationTarget,
    max_images: usize,
) -> impl Iterator<Item = (usize, &str)> {
    target
        .image_sources
        .iter()
        .enumerate()
        .map(|(slot, src)| (slot, src.trim()))
        .filter(|(_, src)| !src.is_empty())
        .take(max_images)
}

pub fn compute_content_signature(target: &FilterEvaluationTarget, max_images: usize) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"l4a-filter-content-v2\0");
    hasher.update(target.target_key.as_bytes());
    hasher.update(b"\0");
    if let Some(ref aid) = target.addon_id {
        hasher.update(aid.as_str().as_bytes());
    }
    hasher.update(b"\0");
    if let Some(wid) = target.workshop_id {
        hasher.update(wid.as_u64().to_le_bytes());
    }
    hasher.update(b"\0");
    hasher.update(target.title.as_bytes());
    hasher.update(b"\0");
    hasher.update(target.description.as_deref().unwrap_or("").as_bytes());
    hasher.update(b"\0");
    for tag in &target.tags {
        hasher.update(tag.as_bytes());
        hasher.update(b"\x1f");
    }
    hasher.update(b"\0");
    hasher.update((target.image_sources.len() as u64).to_le_bytes());
    for (slot, img) in indexed_image_sources(target, max_images) {
        hasher.update((slot as u64).to_le_bytes());
        hasher.update(img.as_bytes());
        hasher.update(b"\x1f");
    }
    hasher.update(b"\0");
    hasher.update(target.revision_hint.as_deref().unwrap_or("").as_bytes());

    hex::encode(hasher.finalize())
}
