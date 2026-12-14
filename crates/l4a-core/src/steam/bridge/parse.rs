use crate::workshop::providers::{i64_from_str_or_num, u64_from_str_or_num};
use chrono::{TimeZone, Utc};
use l4a_protocol::{
    MetadataSource, WorkshopDependency, WorkshopFileType, WorkshopId, WorkshopItemRecord,
    WorkshopItemStatus,
};
use serde::Deserialize;
use serde_json::Value;
use std::str::FromStr;

#[derive(Deserialize)]
#[serde(untagged)]
enum SdkTag {
    Str(String),
    Obj { tag: String },
    Other(serde::de::IgnoredAny),
}

impl SdkTag {
    fn into_string(self) -> Option<String> {
        match self {
            Self::Str(s) | Self::Obj { tag: s } => Some(s),
            Self::Other(_) => None,
        }
    }
}

#[derive(Deserialize)]
struct SdkItemPayload {
    publishedfileid: String,
    #[serde(default, deserialize_with = "u64_from_str_or_num")]
    consumer_app_id: Option<u64>,
    #[serde(default, deserialize_with = "u64_from_str_or_num")]
    consumer_appid: Option<u64>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    creator_steam_id: Option<String>,
    #[serde(default)]
    creator: Option<String>,
    #[serde(default)]
    creator_name: Option<String>,
    #[serde(default)]
    preview_url: Option<String>,
    #[serde(default, deserialize_with = "u64_from_str_or_num")]
    file_size: Option<u64>,
    #[serde(default, deserialize_with = "i64_from_str_or_num")]
    time_created: Option<i64>,
    #[serde(default, deserialize_with = "i64_from_str_or_num")]
    time_updated: Option<i64>,
    #[serde(default)]
    tags: Option<Vec<SdkTag>>,
    #[serde(default)]
    file_type: Option<String>,
    #[serde(default)]
    child_item_ids: Option<Vec<String>>,
    #[serde(default, deserialize_with = "u64_from_str_or_num")]
    subscriptions: Option<u64>,
    #[serde(default, deserialize_with = "u64_from_str_or_num")]
    favorites: Option<u64>,
}

fn is_foreign_app(app_id: Option<u64>) -> bool {
    app_id.is_some_and(|id| id > 0 && id != u64::from(l4a_protocol::L4D2_APP_ID))
}

pub(super) fn sdk_value_is_foreign_app(val: &Value) -> bool {
    let app_id = val
        .get("consumer_app_id")
        .or_else(|| val.get("consumer_appid"))
        .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse::<u64>().ok()));
    is_foreign_app(app_id)
}

pub fn parse_sdk_item_value(val: &Value) -> Option<WorkshopItemRecord> {
    let payload: SdkItemPayload = serde_json::from_value(val.clone()).ok()?;
    if is_foreign_app(payload.consumer_app_id.or(payload.consumer_appid)) {
        return None;
    }
    let workshop_id = WorkshopId::from_str(&payload.publishedfileid).ok()?;
    let file_type = match payload.file_type.as_deref() {
        Some("collection") => WorkshopFileType::Collection,
        _ => WorkshopFileType::Item,
    };
    let child_ids: Vec<WorkshopId> = payload
        .child_item_ids
        .unwrap_or_default()
        .into_iter()
        .filter_map(|s| WorkshopId::from_str(&s).ok())
        .collect();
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
        title: payload.title.unwrap_or_default(),
        description: payload.description,
        creator_steam_id: payload
            .creator_steam_id
            .or(payload.creator)
            .filter(|s| !s.is_empty()),
        creator_name: payload.creator_name.filter(|s| !s.is_empty()),
        preview_url: payload.preview_url.filter(|s| !s.is_empty()),
        previews: Vec::new(),
        file_url: None,
        file_size: payload.file_size,
        time_created: payload.time_created,
        time_updated: payload.time_updated,
        tags: payload
            .tags
            .unwrap_or_default()
            .into_iter()
            .filter_map(SdkTag::into_string)
            .collect(),
        dependencies,
        collection_children,
        subscriptions: payload.subscriptions,
        favorites: payload.favorites,
        source: MetadataSource::SteamworksSdk,
        fetched_at,
    })
}
