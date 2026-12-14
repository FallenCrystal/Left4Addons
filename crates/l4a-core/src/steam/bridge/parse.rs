use chrono::{TimeZone, Utc};
use l4a_protocol::{
    MetadataSource, WorkshopDependency, WorkshopFileType, WorkshopId, WorkshopItemRecord,
    WorkshopItemStatus,
};
use serde_json::Value;
use std::str::FromStr;

pub(super) fn sdk_value_is_foreign_app(val: &Value) -> bool {
    val.get("consumer_app_id")
        .or_else(|| val.get("consumer_appid"))
        .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse::<u64>().ok()))
        .is_some_and(|app_id| app_id > 0 && app_id != u64::from(l4a_protocol::L4D2_APP_ID))
}

pub fn parse_sdk_item_value(val: &Value) -> Option<WorkshopItemRecord> {
    if sdk_value_is_foreign_app(val) {
        return None;
    }
    let raw_id = val.get("publishedfileid")?.as_str()?;
    let workshop_id = WorkshopId::from_str(raw_id).ok()?;
    let title = val
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let description = val
        .get("description")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let creator_steam_id = val
        .get("creator_steam_id")
        .or_else(|| val.get("creator"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let creator_name = val
        .get("creator_name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let preview_url = val
        .get("preview_url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let file_size = val.get("file_size").and_then(Value::as_u64).or_else(|| {
        val.get("file_size")
            .and_then(Value::as_str)?
            .parse::<u64>()
            .ok()
    });
    let time_created = val.get("time_created").and_then(Value::as_i64);
    let time_updated = val.get("time_updated").and_then(Value::as_i64);
    let tags = val
        .get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| {
                    v.as_str()
                        .or_else(|| v.get("tag").and_then(Value::as_str))
                        .map(ToString::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    let file_type = match val.get("file_type").and_then(Value::as_str) {
        Some("collection") => WorkshopFileType::Collection,
        _ => WorkshopFileType::Item,
    };
    let child_ids: Vec<WorkshopId> = val
        .get("child_item_ids")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .filter_map(|s| WorkshopId::from_str(s).ok())
                .collect()
        })
        .unwrap_or_default();

    let (dependencies, collection_children) = if file_type == WorkshopFileType::Collection {
        (Vec::new(), child_ids)
    } else {
        (
            child_ids
                .into_iter()
                .map(|id| WorkshopDependency {
                    workshop_id: id,
                    title: None,
                    required: true,
                })
                .collect(),
            Vec::new(),
        )
    };

    let fetched_at = Utc
        .timestamp_opt(Utc::now().timestamp(), 0)
        .single()
        .unwrap_or_else(Utc::now);

    Some(WorkshopItemRecord {
        workshop_id,
        file_type,
        status: WorkshopItemStatus::Active,
        title,
        description,
        creator_steam_id,
        creator_name,
        preview_url,
        previews: Vec::new(),
        file_url: None,
        file_size,
        time_created,
        time_updated,
        tags,
        dependencies,
        collection_children,
        subscriptions: val.get("subscriptions").and_then(Value::as_u64),
        favorites: val.get("favorites").and_then(Value::as_u64),
        source: MetadataSource::SteamworksSdk,
        fetched_at,
    })
}
