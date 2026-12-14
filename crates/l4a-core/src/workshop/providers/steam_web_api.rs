use super::{i64_from_str_or_num, send_json, u64_from_str_or_num};
use crate::mirror::MirrorRouter;
use crate::workshop::error::WorkshopError;
use crate::workshop::provider::{ProviderCapabilities, WorkshopProvider};
use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use l4a_protocol::{
    MetadataSource, WorkshopCollectionRecord, WorkshopFetchOutcome, WorkshopFileType, WorkshopId,
    WorkshopItemRecord, WorkshopItemStatus,
};
use reqwest::Method;
use serde::Deserialize;
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_STEAM_API_BASE: &str = "https://api.steampowered.com";
const STEAM_WEB_API_BATCH_SIZE: usize = 100;

#[derive(Deserialize)]
struct PublishedFileDetailsEnvelope {
    response: Option<PublishedFileDetailsResponse>,
}

#[derive(Deserialize)]
struct PublishedFileDetailsResponse {
    publishedfiledetails: Option<Vec<SteamPublishedFileDetail>>,
}

#[derive(Deserialize)]
struct CollectionDetailsEnvelope {
    response: Option<CollectionDetailsResponse>,
}

#[derive(Deserialize)]
struct CollectionDetailsResponse {
    collectiondetails: Option<Vec<SteamCollectionDetail>>,
}

#[derive(Deserialize)]
struct SteamCollectionDetail {
    result: Option<i64>,
    #[serde(default)]
    children: Option<Vec<PublishedFileRef>>,
}

#[derive(Deserialize)]
struct PublishedFileRef {
    publishedfileid: Option<String>,
}

#[derive(Deserialize)]
struct SteamTag {
    tag: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum FileTypeField {
    Num(u64),
    Str(String),
    Other(serde::de::IgnoredAny),
}

impl FileTypeField {
    fn is_collection(&self) -> bool {
        match self {
            Self::Num(n) => *n == 2,
            Self::Str(s) => s == "2" || s.eq_ignore_ascii_case("collection"),
            Self::Other(_) => false,
        }
    }
}

#[derive(Deserialize)]
struct SteamPublishedFileDetail {
    publishedfileid: Option<String>,
    result: Option<i64>,
    #[serde(default, deserialize_with = "u64_from_str_or_num")]
    consumer_app_id: Option<u64>,
    #[serde(default, deserialize_with = "u64_from_str_or_num")]
    consumer_appid: Option<u64>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    creator: Option<String>,
    #[serde(default)]
    preview_url: Option<String>,
    #[serde(default)]
    file_url: Option<String>,
    #[serde(default, deserialize_with = "u64_from_str_or_num")]
    file_size: Option<u64>,
    #[serde(default, deserialize_with = "i64_from_str_or_num")]
    time_created: Option<i64>,
    #[serde(default, deserialize_with = "i64_from_str_or_num")]
    time_updated: Option<i64>,
    #[serde(default)]
    tags: Option<Vec<SteamTag>>,
    #[serde(default)]
    filetype: Option<FileTypeField>,
    #[serde(default)]
    file_type: Option<FileTypeField>,
    #[serde(default)]
    children: Option<Vec<PublishedFileRef>>,
    #[serde(default, deserialize_with = "u64_from_str_or_num")]
    subscriptions: Option<u64>,
    #[serde(default, deserialize_with = "u64_from_str_or_num")]
    favorited: Option<u64>,
}

fn parse_child_ids(children: Option<Vec<PublishedFileRef>>) -> Vec<WorkshopId> {
    children
        .unwrap_or_default()
        .into_iter()
        .filter_map(|c| c.publishedfileid)
        .filter_map(|s| WorkshopId::from_str(&s).ok())
        .collect()
}

pub struct SteamWebApiProvider {
    base_url: String,
    mirror: Arc<MirrorRouter>,
    timeout: Duration,
}

impl SteamWebApiProvider {
    pub fn new(mirror: Arc<MirrorRouter>) -> Self {
        Self::with_base_url(DEFAULT_STEAM_API_BASE, mirror)
    }

    pub fn with_base_url(base_url: impl Into<String>, mirror: Arc<MirrorRouter>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            mirror,
            timeout: Duration::from_secs(10),
        }
    }
}

#[async_trait]
impl WorkshopProvider for SteamWebApiProvider {
    fn name(&self) -> &str {
        "steam-web-api"
    }

    fn source_kind(&self) -> MetadataSource {
        MetadataSource::SteamWebApi
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            fetch_items: true,
            fetch_collection: true,
            search: false,
            provides_file_url: true,
            provides_dependencies: false,
            supports_status_tombstone: true,
        }
    }

    async fn fetch_items(
        &self,
        ids: &[WorkshopId],
    ) -> Result<Vec<WorkshopFetchOutcome>, WorkshopError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }

        let url = format!(
            "{}/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
            self.base_url
        );

        let now = Utc::now();
        let fetched_at = Utc
            .timestamp_opt(now.timestamp(), 0)
            .single()
            .unwrap_or(now);
        let mut outcomes = Vec::with_capacity(ids.len());
        let mut had_transient_failure = false;

        for chunk in ids.chunks(STEAM_WEB_API_BATCH_SIZE) {
            let mut params = Vec::with_capacity(chunk.len() + 1);
            params.push(("itemcount".to_string(), chunk.len().to_string()));
            for (idx, id) in chunk.iter().enumerate() {
                params.push((format!("publishedfileids[{idx}]"), id.to_string()));
            }

            let envelope: PublishedFileDetailsEnvelope = send_json(
                &self.mirror,
                Method::POST,
                &url,
                self.timeout,
                "steam_web_api.item_details",
                false,
                |req, _, method| {
                    if *method == Method::POST {
                        req.form(&params)
                    } else {
                        req
                    }
                },
            )
            .await?;
            let details = envelope
                .response
                .and_then(|r| r.publishedfiledetails)
                .ok_or_else(|| WorkshopError::Parse("缺少 publishedfiledetails 字段".into()))?;

            for entry in details {
                let Some(wid) = entry
                    .publishedfileid
                    .as_deref()
                    .and_then(|s| WorkshopId::from_str(s).ok())
                else {
                    continue;
                };

                match entry.result {
                    Some(1) => {
                        let consumer_app_id = entry.consumer_app_id.or(entry.consumer_appid);
                        if let Some(app_id) = consumer_app_id.filter(|&id| id > 0) {
                            if app_id != u64::from(l4a_protocol::L4D2_APP_ID) {
                                outcomes.push(WorkshopFetchOutcome::Removed {
                                    workshop_id: wid,
                                    source: MetadataSource::SteamWebApi,
                                    observed_at: now,
                                    reason: Some(format!(
                                        "非求生之路 2 创意工坊条目 (consumer_app_id={app_id})"
                                    )),
                                });
                                continue;
                            }
                        }

                        let is_collection = entry
                            .filetype
                            .or(entry.file_type)
                            .is_some_and(|ft| ft.is_collection());
                        let file_type = if is_collection {
                            WorkshopFileType::Collection
                        } else {
                            WorkshopFileType::Item
                        };
                        let collection_children = if is_collection {
                            parse_child_ids(entry.children)
                        } else {
                            Vec::new()
                        };

                        outcomes.push(WorkshopFetchOutcome::Found {
                            item: WorkshopItemRecord {
                                workshop_id: wid,
                                file_type,
                                status: WorkshopItemStatus::Active,
                                title: entry.title.unwrap_or_default(),
                                description: entry.description,
                                creator_steam_id: entry.creator.filter(|s| !s.is_empty()),
                                creator_name: None,
                                preview_url: entry
                                    .preview_url
                                    .as_deref()
                                    .and_then(crate::workshop::resolver::normalize_workshop_url),
                                previews: Vec::new(),
                                file_url: entry
                                    .file_url
                                    .as_deref()
                                    .and_then(crate::workshop::resolver::normalize_workshop_url),
                                file_size: entry.file_size,
                                time_created: entry.time_created,
                                time_updated: entry.time_updated,
                                tags: entry
                                    .tags
                                    .unwrap_or_default()
                                    .into_iter()
                                    .filter_map(|t| t.tag)
                                    .collect(),
                                dependencies: Vec::new(),
                                collection_children,
                                subscriptions: entry.subscriptions,
                                favorites: entry.favorited,
                                source: MetadataSource::SteamWebApi,
                                fetched_at,
                            },
                        });
                    }
                    Some(9) => outcomes.push(WorkshopFetchOutcome::Removed {
                        workshop_id: wid,
                        source: MetadataSource::SteamWebApi,
                        observed_at: now,
                        reason: Some("Steam Web API result=9 (FileNotFound)".into()),
                    }),
                    Some(15) => outcomes.push(WorkshopFetchOutcome::PrivateOrUnavailable {
                        workshop_id: wid,
                        source: MetadataSource::SteamWebApi,
                        observed_at: now,
                        reason: Some("Steam Web API result=15 (AccessDenied)".into()),
                    }),
                    // 超时或缺少状态的条目在批量查询时由其他数据源补查；若整批全部失败则返回错误。
                    _ => {
                        had_transient_failure = true;
                    }
                }
            }
        }

        if outcomes.is_empty() && had_transient_failure {
            return Err(WorkshopError::Provider(
                "Steam Web API 条目状态暂时不可用".into(),
            ));
        }

        Ok(outcomes)
    }

    async fn fetch_collection_children(
        &self,
        collection_id: WorkshopId,
    ) -> Result<(WorkshopItemStatus, Vec<WorkshopId>), WorkshopError> {
        let url = format!(
            "{}/ISteamRemoteStorage/GetCollectionDetails/v1/",
            self.base_url
        );
        let params = vec![
            ("collectioncount".to_string(), "1".to_string()),
            ("publishedfileids[0]".to_string(), collection_id.to_string()),
        ];

        let envelope: CollectionDetailsEnvelope = send_json(
            &self.mirror,
            Method::POST,
            &url,
            self.timeout,
            "steam_web_api.collection_details",
            false,
            |req, _, method| {
                if *method == Method::POST {
                    req.form(&params)
                } else {
                    req
                }
            },
        )
        .await?;
        let details = envelope
            .response
            .and_then(|r| r.collectiondetails)
            .and_then(|mut a| a.drain(..).next())
            .ok_or_else(|| WorkshopError::Parse("缺少 collectiondetails".into()))?;

        let result_code = details
            .result
            .ok_or_else(|| WorkshopError::Parse("collectiondetails 缺少 result 字段".into()))?;
        let col_status = match result_code {
            1 => WorkshopItemStatus::Active,
            9 => WorkshopItemStatus::Removed,
            _ => WorkshopItemStatus::PrivateOrUnavailable,
        };

        Ok((col_status, parse_child_ids(details.children)))
    }

    async fn fetch_collection(
        &self,
        collection_id: WorkshopId,
    ) -> Result<WorkshopCollectionRecord, WorkshopError> {
        let (mut col_status, mut child_ids) = self.fetch_collection_children(collection_id).await?;

        let outcomes = if col_status == WorkshopItemStatus::Active {
            let mut query_ids = vec![collection_id];
            query_ids.extend(child_ids.iter().copied());
            self.fetch_items(&query_ids).await?
        } else {
            Vec::new()
        };
        let mut collection_rejected = false;
        let mut by_id: HashMap<WorkshopId, WorkshopItemRecord> = HashMap::new();
        for outcome in outcomes {
            match outcome {
                WorkshopFetchOutcome::Found { item } => {
                    by_id.insert(item.workshop_id, item);
                }
                WorkshopFetchOutcome::Removed { workshop_id, .. }
                    if workshop_id == collection_id =>
                {
                    col_status = WorkshopItemStatus::Removed;
                    collection_rejected = true;
                }
                WorkshopFetchOutcome::PrivateOrUnavailable { workshop_id, .. }
                    if workshop_id == collection_id =>
                {
                    col_status = WorkshopItemStatus::PrivateOrUnavailable;
                    collection_rejected = true;
                }
                _ => {}
            }
        }
        if collection_rejected {
            child_ids.clear();
            by_id.clear();
        }

        let col_meta = by_id.remove(&collection_id);
        let items: Vec<WorkshopItemRecord> =
            child_ids.iter().filter_map(|id| by_id.remove(id)).collect();

        Ok(WorkshopCollectionRecord {
            collection_id,
            status: col_status,
            title: col_meta.as_ref().map(|m| m.title.clone()),
            description: col_meta.as_ref().and_then(|m| m.description.clone()),
            preview_url: col_meta.as_ref().and_then(|m| m.preview_url.clone()),
            child_ids,
            items,
            source: MetadataSource::SteamWebApi,
            fetched_at: Utc::now(),
        })
    }
}
