use super::normalize_workshop_url;
use l4a_protocol::{
    MetadataSource, WorkshopFetchOutcome, WorkshopFileType, WorkshopId, WorkshopItemRecord,
};
use std::collections::{HashMap, HashSet};

pub(super) fn apply_fetch_outcome(
    results: &mut HashMap<WorkshopId, WorkshopFetchOutcome>,
    deps_authoritative: &mut HashSet<WorkshopId>,
    provides_dependencies: bool,
    outcome: WorkshopFetchOutcome,
) {
    let id = outcome.workshop_id();
    if provides_dependencies && matches!(outcome, WorkshopFetchOutcome::Found { .. }) {
        deps_authoritative.insert(id);
    }
    match (results.get_mut(&id), outcome) {
        (
            Some(WorkshopFetchOutcome::Found { item: existing }),
            WorkshopFetchOutcome::Found { item: incoming },
        ) => {
            merge_item_fields(existing, incoming);
        }
        (
            Some(slot @ WorkshopFetchOutcome::PrivateOrUnavailable { .. }),
            found @ WorkshopFetchOutcome::Found { .. },
        ) => {
            // 登录态 Steamworks SDK 对仅好友可见或私密条目可返回真实元数据，覆盖未登录来源的不可用结果。
            *slot = found;
        }
        (Some(_), WorkshopFetchOutcome::Found { .. }) => {
            // 已有明确 Removed 时不随意用其它来源的 Found 覆盖
        }
        (None, other) => {
            results.insert(id, other);
        }
        (
            Some(slot @ WorkshopFetchOutcome::Found { .. }),
            tombstone @ WorkshopFetchOutcome::Removed { .. },
        ) => {
            let from_catalog_cache = matches!(
                slot,
                WorkshopFetchOutcome::Found { item }
                    if item.source == MetadataSource::CatalogServer
            );
            if from_catalog_cache {
                *slot = tombstone;
            }
        }
        (
            Some(WorkshopFetchOutcome::Found { .. }),
            WorkshopFetchOutcome::PrivateOrUnavailable { .. },
        ) => {}
        (Some(slot), other) => {
            *slot = other;
        }
    }
}

pub(super) fn merge_item_fields(existing: &mut WorkshopItemRecord, incoming: WorkshopItemRecord) {
    if incoming.file_type == WorkshopFileType::Collection {
        existing.file_type = WorkshopFileType::Collection;
    }
    let incoming_newer = match (existing.time_updated, incoming.time_updated) {
        (Some(e), Some(i)) => i > e,
        (None, Some(_)) => true,
        _ => false,
    };
    if incoming_newer {
        if !incoming.title.trim().is_empty() {
            existing.title = incoming.title.clone();
        }
        if incoming.time_updated.is_some() {
            existing.time_updated = incoming.time_updated;
        }
        if incoming.file_size.is_some() {
            existing.file_size = incoming.file_size;
        }
        if incoming.file_url.is_some() {
            existing.file_url = incoming.file_url.clone();
        }
        if matches!(
            incoming.source,
            MetadataSource::SteamworksSdk
                | MetadataSource::SteamKit
                | MetadataSource::CatalogServer
        ) && !incoming.dependencies.is_empty()
        {
            existing.dependencies = incoming.dependencies.clone();
        }
    }

    if existing.title.trim().is_empty() && !incoming.title.trim().is_empty() {
        existing.title = incoming.title;
    }
    if existing.description.is_none() {
        existing.description = incoming.description;
    }
    if existing.creator_steam_id.is_none() {
        existing.creator_steam_id = incoming.creator_steam_id;
    }
    if existing.creator_name.is_none() {
        existing.creator_name = incoming.creator_name;
    }
    if existing.preview_url.is_none() {
        existing.preview_url = incoming.preview_url;
    }
    if existing.previews.is_empty() && !incoming.previews.is_empty() {
        existing.previews = incoming.previews;
    }
    if existing.file_url.is_none() {
        existing.file_url = incoming.file_url;
    }
    if existing.file_size.is_none() {
        existing.file_size = incoming.file_size;
    }
    if existing.time_created.is_none() {
        existing.time_created = incoming.time_created;
    }
    if existing.time_updated.is_none() {
        existing.time_updated = incoming.time_updated;
    }
    if existing.tags.is_empty() && !incoming.tags.is_empty() {
        existing.tags = incoming.tags;
    }
    if existing.dependencies.is_empty() && !incoming.dependencies.is_empty() {
        existing.dependencies = incoming.dependencies;
    }
    if existing.collection_children.is_empty() && !incoming.collection_children.is_empty() {
        existing.collection_children = incoming.collection_children;
    }
}

pub(super) fn normalize_item_urls(item: &mut WorkshopItemRecord) {
    item.preview_url = item.preview_url.as_deref().and_then(normalize_workshop_url);
    for preview in &mut item.previews {
        preview.url = preview.url.as_deref().and_then(normalize_workshop_url);
    }
    item.file_url = item.file_url.as_deref().and_then(normalize_workshop_url);
}
