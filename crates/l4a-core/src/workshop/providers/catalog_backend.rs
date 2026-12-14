use super::send_json;
use crate::db::repo::metadata::serialize_enum;
use crate::mirror::MirrorRouter;
use crate::workshop::error::WorkshopError;
use crate::workshop::provider::{ProviderCapabilities, WorkshopProvider};
use async_trait::async_trait;
use chrono::Utc;
use l4a_protocol::{
    BatchItemsRequest, BatchItemsResponse, MetadataSource, SearchQuery, SearchResponse,
    WorkshopCollectionRecord, WorkshopFetchOutcome, WorkshopId, WorkshopItemStatus,
};
use reqwest::Method;
use std::sync::Arc;
use std::time::Duration;

// At the maximum 15s Steam timeout, the catalog server can spend up to 2s waiting for a
// local search slot and 5s executing the SQLite fallback, plus response transfer margin.
pub const SEARCH_TIMEOUT: Duration = Duration::from_secs(30);

/// 接入自托管 `l4a-server` 创意工坊信息管理后端的客户端 Provider。
pub struct CatalogBackendProvider {
    base_url: String,
    mirror: Arc<MirrorRouter>,
    timeout: Duration,
    search_timeout: Duration,
}

impl CatalogBackendProvider {
    pub fn new(base_url: impl Into<String>, mirror: Arc<MirrorRouter>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            mirror,
            timeout: Duration::from_secs(15),
            search_timeout: SEARCH_TIMEOUT,
        }
    }

    pub fn search_timeout(&self) -> Duration {
        self.search_timeout
    }
}

#[async_trait]
impl WorkshopProvider for CatalogBackendProvider {
    fn name(&self) -> &str {
        "catalog-server"
    }

    fn source_kind(&self) -> MetadataSource {
        MetadataSource::CatalogServer
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            fetch_items: true,
            fetch_collection: true,
            search: true,
            provides_file_url: true,
            provides_dependencies: true,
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
        let url = format!("{}/api/v1/items/batch", self.base_url);
        let payload = BatchItemsRequest {
            ids: ids.to_vec(),
            force_refresh: false,
        };
        let batch: BatchItemsResponse = send_json(
            &self.mirror,
            Method::POST,
            &url,
            self.timeout,
            "catalog.items.batch",
            false,
            |req, _, method| {
                if *method == Method::POST {
                    req.json(&payload)
                } else {
                    req
                }
            },
        )
        .await?;
        let now = Utc::now();

        let outcomes = batch
            .items
            .into_iter()
            .map(|mut item| {
                item.source = MetadataSource::CatalogServer;
                match item.status {
                    WorkshopItemStatus::Removed => WorkshopFetchOutcome::Removed {
                        workshop_id: item.workshop_id,
                        source: MetadataSource::CatalogServer,
                        observed_at: now,
                        reason: Some("Catalog Server 标记该条目已下架".to_string()),
                    },
                    WorkshopItemStatus::PrivateOrUnavailable => {
                        WorkshopFetchOutcome::PrivateOrUnavailable {
                            workshop_id: item.workshop_id,
                            source: MetadataSource::CatalogServer,
                            observed_at: now,
                            reason: Some("Catalog Server 标记该条目为私密或不可用".to_string()),
                        }
                    }
                    WorkshopItemStatus::Active | WorkshopItemStatus::Unknown => {
                        WorkshopFetchOutcome::Found { item }
                    }
                }
            })
            .collect();

        Ok(outcomes)
    }

    async fn fetch_collection(
        &self,
        collection_id: WorkshopId,
    ) -> Result<WorkshopCollectionRecord, WorkshopError> {
        let url = format!("{}/api/v1/collections/{collection_id}", self.base_url);
        send_json(
            &self.mirror,
            Method::GET,
            &url,
            self.timeout,
            "catalog.collection",
            false,
            |req, _, _| req,
        )
        .await
    }

    async fn search(&self, query: &SearchQuery) -> Result<SearchResponse, WorkshopError> {
        let url = format!("{}/api/v1/items/search", self.base_url);

        let page = query.page.max(1);
        let page_size = if query.page_size == 0 {
            30
        } else {
            query.page_size.clamp(1, 100)
        };
        let mut params = vec![
            ("page", page.to_string()),
            ("pageSize", page_size.to_string()),
        ];
        if let Some(trimmed) = query
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let normalized = l4a_protocol::normalize_steam_workshop_url_query(trimmed)
                .unwrap_or_else(|| trimmed.to_string());
            params.push(("q", normalized));
        }
        for (key, value) in [
            ("tag", query.tag.as_deref()),
            ("lang", query.language.as_deref()),
            ("searchTarget", query.search_target.as_deref()),
        ] {
            if let Some(trimmed) = value.map(str::trim).filter(|s| !s.is_empty()) {
                params.push((key, trimmed.to_string()));
            }
        }
        if let Some(status) = query.status {
            let status_str = serialize_enum(&status);
            if !status_str.is_empty() {
                params.push(("status", status_str));
            }
        }
        if let Some(ref sort) = query.sort {
            if !sort.trim().is_empty() {
                params.push(("sort", sort.clone()));
            }
        }
        if let Some(file_type) = query.file_type {
            let ft_str = serialize_enum(&file_type);
            if !ft_str.is_empty() {
                params.push(("fileType", ft_str));
            }
        }
        if let Some(search_source) = query.search_source {
            params.push(("source", search_source.as_str().to_string()));
        }

        send_json(
            &self.mirror,
            Method::GET,
            &url,
            self.search_timeout,
            "catalog.search",
            true,
            |req, hop, _| if hop == 0 { req.query(&params) } else { req },
        )
        .await
    }
}
