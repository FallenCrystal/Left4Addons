use crate::db::{CatalogIndexPolicy, QueryAbortedError};
use crate::sync::with_catalog_source;
use crate::upstream::{
    SteamSearchTarget, WorkshopObservation, WorkshopQueryPage,
    QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE, QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
    QUERY_TYPE_RANKED_BY_TEXT_SEARCH, QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
    QUERY_TYPE_RANKED_BY_TREND, QUERY_TYPE_RANKED_BY_VOTE,
};
use l4a_protocol::{
    MetadataSource, SearchQuery, SearchResponse, SearchSource, WorkshopFetchOutcome,
    WorkshopItemRecord, WorkshopItemStatus,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchExecutionMode {
    Steam,
    Catalog,
    CatalogFallback,
}

impl SearchExecutionMode {
    pub fn as_header_value(self) -> &'static str {
        match self {
            Self::Steam => "steam",
            Self::Catalog => "catalog",
            Self::CatalogFallback => "catalog-fallback",
        }
    }

    pub fn effective_source(self) -> SearchSource {
        match self {
            Self::Steam => SearchSource::Steam,
            Self::Catalog | Self::CatalogFallback => SearchSource::Catalog,
        }
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum SearchServiceError {
    #[error("{0}")]
    UnsupportedForSource(String),
    #[error("{0}")]
    SteamUnavailable(String),
}

#[derive(Debug, Clone)]
pub struct CatalogSearchOutput {
    pub response: SearchResponse,
    pub mode: SearchExecutionMode,
    pub(crate) steam_ranked: bool,
}

impl CatalogSearchOutput {
    pub(super) fn from_response(mut response: SearchResponse, mode: SearchExecutionMode) -> Self {
        response.items = response
            .items
            .into_iter()
            .map(with_catalog_source)
            .collect();
        Self {
            response,
            mode,
            steam_ranked: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SteamSortPlan {
    pub(super) query_type: u32,
    pub(super) days: Option<u32>,
}

#[derive(Clone, Copy)]
pub(super) struct SteamFetchCtx {
    pub(super) app_id: u32,
    pub(super) cache_ttl: Duration,
    pub(super) steam_timeout: Duration,
    pub(super) deadline: Instant,
    pub(super) cache_steam_results: bool,
    pub(super) restriction_generation: u64,
}

#[derive(Debug, Clone, thiserror::Error)]
pub(super) enum SteamSearchError {
    #[error("{0}")]
    Unavailable(String),
    #[error("保存 Steam 可见性失败: {0}")]
    Visibility(String),
    #[error("{0}")]
    VisibilityAborted(#[from] QueryAbortedError),
}

pub(super) enum ExactLookup {
    Indexed,
    ReadThroughDisabled,
    LocalRestricted,
    Steam(Option<Arc<WorkshopObservation>>),
    Unavailable(String),
}

#[derive(Clone, Copy)]
pub(super) struct Pagination {
    pub(super) page: u32,
    pub(super) size: u32,
    pub(super) offset: usize,
}

impl Pagination {
    pub(super) fn new(query: &SearchQuery) -> Self {
        let page = query.page.max(1);
        let size = query.page_size.clamp(1, 100);
        let offset = usize::try_from(u64::from(page - 1) * u64::from(size)).unwrap_or(usize::MAX);
        Self { page, size, offset }
    }

    pub(super) fn output(
        self,
        items: Vec<WorkshopItemRecord>,
        total: u64,
        mode: SearchExecutionMode,
    ) -> CatalogSearchOutput {
        CatalogSearchOutput::from_response(
            SearchResponse {
                items,
                total,
                page: self.page,
                page_size: self.size,
                source: MetadataSource::CatalogServer,
            },
            mode,
        )
    }
}

pub(super) struct WarmBatch {
    pub(super) observations: Vec<WorkshopObservation>,
    pub(super) policy: CatalogIndexPolicy,
    pub(super) restriction_generation: u64,
}

pub(super) fn remaining_timeout(deadline: Instant) -> anyhow::Result<Duration> {
    let now = Instant::now();
    if now >= deadline {
        anyhow::bail!("Steam CM 请求超出检索超时预算");
    }
    Ok(deadline - now)
}

pub(super) fn steam_total(page: &WorkshopQueryPage) -> u64 {
    page.total.max(page.outcomes.len() as u64)
}

pub(crate) fn is_steam_only_sort(query: &SearchQuery) -> bool {
    matches!(
        query
            .sort
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("trend" | "toprated")
    )
}

pub(super) fn steam_incompatible_reason(
    query: &SearchQuery,
    is_direct_exact: bool,
) -> Option<&'static str> {
    if query
        .status
        .is_some_and(|status| status != WorkshopItemStatus::Active)
    {
        return Some("steam 搜索源仅支持查询 active 状态的公开条目，请改用 catalog 搜索源");
    }
    if is_direct_exact {
        return None;
    }
    match query
        .sort
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("updated_asc" | "title") => {
            Some("steam 搜索源不支持 updated_asc / title 排序，请改用 catalog 搜索源")
        }
        _ => None,
    }
}

pub(super) fn resolve_sort_plan(sort: Option<&str>, has_query: bool) -> SteamSortPlan {
    match sort.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("trend") => SteamSortPlan {
            query_type: QUERY_TYPE_RANKED_BY_TREND,
            days: Some(7),
        },
        Some("toprated") => SteamSortPlan {
            query_type: QUERY_TYPE_RANKED_BY_VOTE,
            days: None,
        },
        Some("subscriptions" | "totalprofiles" | "popular") => SteamSortPlan {
            query_type: QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
            days: None,
        },
        Some("updated" | "lastupdated") => SteamSortPlan {
            query_type: QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
            days: None,
        },
        Some("newest" | "mostrecent") => SteamSortPlan {
            query_type: QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
            days: None,
        },
        _ if has_query => SteamSortPlan {
            query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            days: None,
        },
        _ => SteamSortPlan {
            query_type: QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
            days: None,
        },
    }
}

pub(super) fn parsed_steam_target(raw: Option<&str>) -> Option<SteamSearchTarget> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("title" | "1") => Some(SteamSearchTarget::Title),
        Some("description" | "desc" | "2") => Some(SteamSearchTarget::Description),
        _ => None,
    }
}

pub(super) fn is_public_active_for_app(obs: &WorkshopObservation, app_id: u32) -> bool {
    obs.listed
        && obs.consumer_appid.is_none_or(|cid| cid == app_id)
        && matches!(
            &obs.outcome,
            WorkshopFetchOutcome::Found { item } if item.status == WorkshopItemStatus::Active
        )
}

pub(super) fn matches_filters(
    item: &WorkshopItemRecord,
    query: &SearchQuery,
    check_tag: bool,
) -> bool {
    if let Some(status) = query.status {
        if item.status != status {
            return false;
        }
    }
    if let Some(ft) = query.file_type {
        if item.file_type != ft {
            return false;
        }
    }
    if check_tag {
        if let Some(tag) = query
            .tag
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !item.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                return false;
            }
        }
    }
    true
}
