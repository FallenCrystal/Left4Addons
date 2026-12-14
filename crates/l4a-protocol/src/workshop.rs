use crate::ids::WorkshopId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WorkshopItemStatus {
    Active,
    Removed,
    PrivateOrUnavailable,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WorkshopFileType {
    #[default]
    Item,
    Collection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum MetadataSource {
    #[serde(alias = "user_contribution", alias = "web_scraper")]
    CatalogServer,
    SteamKit,
    SteamworksSdk,
    SteamWebApi,
    LocalVpk,
    AdminOverride,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct WorkshopDependency {
    pub workshop_id: WorkshopId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default = "crate::default_true")]
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct WorkshopPreview {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub youtube_video_id: Option<String>,
    #[serde(default)]
    pub preview_type: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct WorkshopItemRecord {
    pub workshop_id: WorkshopId,
    #[serde(default)]
    pub file_type: WorkshopFileType,
    #[serde(default)]
    pub status: WorkshopItemStatus,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator_steam_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(as = "Option<Vec<WorkshopPreview>>", optional))]
    pub previews: Vec<WorkshopPreview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_created: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_updated: Option<i64>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<WorkshopDependency>,
    #[serde(default)]
    pub collection_children: Vec<WorkshopId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscriptions: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favorites: Option<u64>,
    pub source: MetadataSource,
    pub fetched_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkshopCollectionRecord {
    pub collection_id: WorkshopId,
    pub status: WorkshopItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_url: Option<String>,
    #[serde(default)]
    pub child_ids: Vec<WorkshopId>,
    #[serde(default)]
    pub items: Vec<WorkshopItemRecord>,
    pub source: MetadataSource,
    pub fetched_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "outcome",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
#[allow(clippy::large_enum_variant)]
pub enum WorkshopFetchOutcome {
    Found {
        item: WorkshopItemRecord,
    },
    Removed {
        workshop_id: WorkshopId,
        source: MetadataSource,
        observed_at: DateTime<Utc>,
        reason: Option<String>,
    },
    PrivateOrUnavailable {
        workshop_id: WorkshopId,
        source: MetadataSource,
        observed_at: DateTime<Utc>,
        reason: Option<String>,
    },
}

impl WorkshopFetchOutcome {
    pub fn workshop_id(&self) -> WorkshopId {
        match self {
            Self::Found { item } => item.workshop_id,
            Self::Removed { workshop_id, .. } | Self::PrivateOrUnavailable { workshop_id, .. } => {
                *workshop_id
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SearchSource {
    #[default]
    Steam,
    Catalog,
}

impl SearchSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Steam => "steam",
            Self::Catalog => "catalog",
        }
    }
}

impl std::fmt::Display for SearchSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for SearchSource {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "steam" => Ok(Self::Steam),
            "catalog" => Ok(Self::Catalog),
            other => Err(format!("无效的搜索源: {other}（仅支持 steam 或 catalog）")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase", default)]
pub struct SearchQuery {
    pub query: Option<String>,
    pub tag: Option<String>,
    pub status: Option<WorkshopItemStatus>,
    pub sort: Option<String>,
    #[cfg_attr(test, ts(as = "Option<u32>", optional))]
    pub page: u32,
    #[cfg_attr(test, ts(as = "Option<u32>", optional))]
    pub page_size: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(type = "'all' | 'title' | 'description'", optional))]
    pub search_target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_type: Option<WorkshopFileType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_source: Option<SearchSource>,
}

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            query: None,
            tag: None,
            status: None,
            sort: None,
            page: 1,
            page_size: 30,
            language: None,
            search_target: None,
            file_type: None,
            search_source: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub items: Vec<WorkshopItemRecord>,
    pub total: u64,
    pub page: u32,
    pub page_size: u32,
    pub source: MetadataSource,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_source_accepts_legacy_catalog_aliases() {
        for raw in [
            r#""catalog_server""#,
            r#""user_contribution""#,
            r#""web_scraper""#,
        ] {
            let parsed: MetadataSource = serde_json::from_str(raw).unwrap();
            assert_eq!(parsed, MetadataSource::CatalogServer);
        }
    }

    #[test]
    fn search_source_serializes_and_parses_steam_and_catalog() {
        assert_eq!(
            serde_json::to_string(&SearchSource::Steam).unwrap(),
            r#""steam""#
        );
        assert_eq!(
            serde_json::to_string(&SearchSource::Catalog).unwrap(),
            r#""catalog""#
        );
        assert_eq!(
            "steam".parse::<SearchSource>().unwrap(),
            SearchSource::Steam
        );
        assert_eq!(
            "CATALOG".parse::<SearchSource>().unwrap(),
            SearchSource::Catalog
        );
        assert!("hybrid".parse::<SearchSource>().is_err());

        let q: SearchQuery = serde_json::from_str(r#"{"searchSource":"catalog"}"#).unwrap();
        assert_eq!(q.search_source, Some(SearchSource::Catalog));
    }
}
