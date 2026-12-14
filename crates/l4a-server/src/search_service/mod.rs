mod language;
mod overlay;
mod steam_fetch;
#[cfg(test)]
mod tests;
mod types;

pub use language::{parse_accept_language, parse_steam_language_tag, resolve_steam_language};
pub(crate) use types::is_steam_only_sort;
pub use types::{CatalogSearchOutput, SearchExecutionMode, SearchServiceError};

use crate::config::{CatalogConfigStore, SyncSection};
use crate::db::{QueryAbortedError, QueryCancelToken, ServerRepo};
use crate::search;
use crate::upstream::{
    SteamSearchRequest, WorkshopUpstream, MATCHING_FILE_TYPE_COLLECTIONS, MATCHING_FILE_TYPE_ITEMS,
};
use l4a_protocol::{SearchQuery, SearchResponse, SearchSource, WorkshopFileType, WorkshopId};
use std::collections::HashSet;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use steam_fetch::{
    CachedSteamPage, SharedExactResult, SharedPageResult, SingleflightMap, MAX_SEARCH_CACHE_ENTRIES,
};
use tokio::sync::{mpsc, Mutex, Semaphore};
use types::{
    parsed_steam_target, resolve_sort_plan, steam_incompatible_reason, steam_total, ExactLookup,
    Pagination, SteamFetchCtx, SteamSearchError, WarmBatch,
};

const MAX_WARM_QUEUE_BATCHES: usize = 16;
const MAX_CONCURRENT_LOCAL_SEARCHES: usize = 4;
const MAX_CONCURRENT_VISIBILITY_WRITES: usize = 2;
const LOCAL_SEARCH_QUEUE_WAIT: Duration = Duration::from_secs(2);
const LOCAL_SEARCH_TIMEOUT: Duration = Duration::from_secs(5);
const VISIBILITY_WRITE_QUEUE_WAIT: Duration = Duration::from_secs(1);
const VISIBILITY_WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const ADMIN_SEARCH_TIMEOUT: Duration = Duration::from_secs(10);

struct CancelOnDrop {
    token: QueryCancelToken,
    armed: bool,
}

impl CancelOnDrop {
    fn new(token: QueryCancelToken) -> Self {
        Self { token, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if self.armed {
            self.token.cancel();
        }
    }
}

pub struct CatalogSearchService {
    config_store: Arc<CatalogConfigStore>,
    repo: Arc<ServerRepo>,
    upstream: Arc<dyn WorkshopUpstream>,
    page_cache: moka::sync::Cache<SteamSearchRequest, CachedSteamPage>,
    inflight_pages: Arc<Mutex<SingleflightMap<SteamSearchRequest, SharedPageResult>>>,
    inflight_exact: Arc<Mutex<SingleflightMap<WorkshopId, SharedExactResult>>>,
    steam_rpc_gate: Arc<Semaphore>,
    local_search_gate: Arc<Semaphore>,
    visibility_write_gate: Arc<Semaphore>,
    local_search_queue_wait: Duration,
    local_search_timeout: Duration,
    visibility_write_queue_wait: Duration,
    visibility_write_timeout: Duration,
    admin_search_timeout: Duration,
    warm_tx: mpsc::Sender<WarmBatch>,
    warm_rx: StdMutex<Option<mpsc::Receiver<WarmBatch>>>,
}

impl CatalogSearchService {
    pub fn new(
        config_store: Arc<CatalogConfigStore>,
        repo: Arc<ServerRepo>,
        upstream: Arc<dyn WorkshopUpstream>,
    ) -> Self {
        let steam_concurrency = config_store.get().steam.request_concurrency.clamp(1, 16);
        // Reserve at least one Steam CM slot for non-search reads/sync when concurrency > 1.
        let search_steam_permits = steam_concurrency.saturating_sub(1).max(1);
        // Reserve at least one reader connection for fast point lookups when reader_pool_size > 1.
        let local_search_permits = repo
            .reader_pool_size()
            .saturating_sub(1)
            .clamp(1, MAX_CONCURRENT_LOCAL_SEARCHES);
        let (warm_tx, warm_rx) = mpsc::channel(MAX_WARM_QUEUE_BATCHES);
        Self {
            config_store,
            repo,
            upstream,
            page_cache: moka::sync::Cache::new(MAX_SEARCH_CACHE_ENTRIES),
            inflight_pages: Arc::new(Mutex::new(SingleflightMap::default())),
            inflight_exact: Arc::new(Mutex::new(SingleflightMap::default())),
            steam_rpc_gate: Arc::new(Semaphore::new(search_steam_permits)),
            local_search_gate: Arc::new(Semaphore::new(local_search_permits)),
            visibility_write_gate: Arc::new(Semaphore::new(MAX_CONCURRENT_VISIBILITY_WRITES)),
            local_search_queue_wait: LOCAL_SEARCH_QUEUE_WAIT,
            local_search_timeout: LOCAL_SEARCH_TIMEOUT,
            visibility_write_queue_wait: VISIBILITY_WRITE_QUEUE_WAIT,
            visibility_write_timeout: VISIBILITY_WRITE_TIMEOUT,
            admin_search_timeout: ADMIN_SEARCH_TIMEOUT,
            warm_tx,
            warm_rx: StdMutex::new(Some(warm_rx)),
        }
    }

    async fn db_call<T: Send + 'static>(
        &self,
        op: impl FnOnce(&ServerRepo) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        self.repo.read_async(op).await
    }

    async fn run_cancellable_local_search<T: Send + 'static>(
        &self,
        queue_wait: Duration,
        exec_timeout: Duration,
        op: impl FnOnce(&ServerRepo, &QueryCancelToken) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let local_gate = Arc::clone(&self.local_search_gate);
        let read_gate = Arc::clone(self.repo.read_gate());
        let (search_permit, reader_permit) = tokio::time::timeout(queue_wait, async move {
            let s_permit = local_gate
                .acquire_owned()
                .await
                .map_err(|_| QueryAbortedError::Busy)?;
            let r_permit = read_gate
                .acquire_owned()
                .await
                .map_err(|_| QueryAbortedError::Busy)?;
            Ok::<_, QueryAbortedError>((s_permit, r_permit))
        })
        .await
        .map_err(|_| anyhow::Error::new(QueryAbortedError::Busy))?
        .map_err(anyhow::Error::new)?;

        let cancel = QueryCancelToken::new();
        let mut cancel_guard = CancelOnDrop::new(cancel.clone());
        let repo = Arc::clone(&self.repo);
        let cancel_for_blocking = cancel.clone();

        // Hold both permits inside the blocking closure so a timed-out or dropped HTTP request
        // cannot admit a new scan or spawn extra threads before SQLite unwinds and returns its reader.
        let handle = tokio::task::spawn_blocking(move || {
            let _search_permit = search_permit;
            let _reader_permit = reader_permit;
            op(&repo, &cancel_for_blocking)
        });

        match tokio::time::timeout(exec_timeout, handle).await {
            Ok(join_res) => {
                cancel_guard.disarm();
                join_res?
            }
            Err(_) => {
                cancel.cancel();
                cancel_guard.disarm();
                Err(QueryAbortedError::Timeout.into())
            }
        }
    }

    pub async fn search_admin(&self, query: &SearchQuery) -> anyhow::Result<SearchResponse> {
        let query = query.clone();
        self.repo
            .run_cancellable_admin_read(
                self.local_search_queue_wait,
                self.admin_search_timeout,
                move |repo, cancel| repo.search_cancellable(&query, false, cancel),
            )
            .await
    }

    pub async fn search(
        self: &Arc<Self>,
        query: &SearchQuery,
        accept_language: Option<&str>,
    ) -> anyhow::Result<CatalogSearchOutput> {
        let pagination = Pagination::new(query);
        let cfg = self.config_store.get();
        let search_cfg = &cfg.search;

        let explicit_source = query.search_source;
        let target_source = explicit_source.unwrap_or(search_cfg.default_source);
        let allow_fallback = explicit_source.is_none();

        let parsed = query.query.as_deref().and_then(search::parse_query);
        let is_pure_url = parsed
            .as_ref()
            .is_some_and(|p| p.exact_workshop_id.is_some() && p.numeric_prefix.is_none());
        let explicit_file_type = query.file_type.is_some();
        let search_target = parsed_steam_target(query.search_target.as_deref());
        let is_hash_exact_id = search_target.is_none()
            && parsed
                .as_ref()
                .is_some_and(|p| p.raw_trimmed.starts_with('#') && p.exact_workshop_id.is_some());
        let is_direct_exact = is_pure_url || is_hash_exact_id;
        let bare_long_exact_id = (!is_direct_exact && search_target.is_none())
            .then(|| {
                parsed
                    .as_ref()
                    .filter(|p| {
                        p.numeric_prefix
                            .as_ref()
                            .is_some_and(|prefix| prefix.len() >= 6)
                    })
                    .and_then(|p| p.exact_workshop_id)
                    .map(WorkshopId)
            })
            .flatten();
        let exact_untyped_id = (!explicit_file_type)
            .then_some(bare_long_exact_id)
            .flatten();

        let mut query = query.clone();
        if !is_direct_exact && query.file_type.is_none() {
            query.file_type = Some(WorkshopFileType::Item);
        }

        if target_source == SearchSource::Catalog {
            if !is_direct_exact && is_steam_only_sort(&query) {
                return Err(SearchServiceError::UnsupportedForSource(
                    "catalog 搜索源不支持 trend / toprated 排序，请改用 steam 搜索源或其它排序"
                        .to_owned(),
                )
                .into());
            }
            return self
                .run_local_only(&query, exact_untyped_id, SearchExecutionMode::Catalog)
                .await;
        }

        if let Some(reason) = steam_incompatible_reason(&query, is_direct_exact) {
            if allow_fallback {
                return self
                    .run_local_only(&query, exact_untyped_id, SearchExecutionMode::Catalog)
                    .await;
            }
            return Err(SearchServiceError::UnsupportedForSource(reason.to_owned()).into());
        }

        let steam_timeout = Duration::from_millis(search_cfg.steam_timeout_ms);
        let ctx = SteamFetchCtx {
            app_id: cfg.steam.app_id,
            cache_ttl: Duration::from_secs(search_cfg.cache_ttl_secs),
            steam_timeout,
            deadline: Instant::now() + steam_timeout,
            cache_steam_results: search_cfg.cache_steam_results,
            restriction_generation: self.repo.search_restriction_generation(),
        };

        if is_direct_exact {
            if let Some(wid) = parsed
                .as_ref()
                .and_then(|p| p.exact_workshop_id)
                .map(WorkshopId)
            {
                return self
                    .search_direct_exact(
                        &query,
                        wid,
                        exact_untyped_id,
                        pagination,
                        ctx,
                        &cfg.sync,
                        allow_fallback,
                    )
                    .await;
            }
        }

        let exact_query = if !explicit_file_type {
            let mut q = query.clone();
            q.file_type = None;
            q
        } else {
            query.clone()
        };

        let mut exact_lookup_unavailable: Option<String> = None;
        let exact_item = if pagination.page == 1 && !is_steam_only_sort(&query) {
            if let Some(wid) = bare_long_exact_id {
                match self
                    .lookup_exact(wid, ctx, &cfg.sync, allow_fallback)
                    .await?
                {
                    ExactLookup::Indexed => {
                        self.load_exact_match(&exact_query, ctx.app_id, None, Some(wid))
                            .await?
                    }
                    ExactLookup::Steam(observation) => {
                        self.load_exact_match(
                            &exact_query,
                            ctx.app_id,
                            observation.as_deref(),
                            None,
                        )
                        .await?
                    }
                    ExactLookup::Unavailable(reason) => {
                        exact_lookup_unavailable = Some(reason);
                        None
                    }
                    ExactLookup::ReadThroughDisabled | ExactLookup::LocalRestricted => None,
                }
            } else {
                None
            }
        } else {
            None
        };

        let search_text = query
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let sort_plan = resolve_sort_plan(query.sort.as_deref(), search_text.is_some());
        let required_tags = query
            .tag
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|tag| vec![tag.to_owned()])
            .unwrap_or_default();
        let request = SteamSearchRequest {
            query_type: sort_plan.query_type,
            file_type: match query.file_type {
                Some(WorkshopFileType::Collection) => MATCHING_FILE_TYPE_COLLECTIONS,
                _ => MATCHING_FILE_TYPE_ITEMS,
            },
            page: pagination.page,
            num_per_page: pagination.size,
            search_text_target: search_text.as_ref().and(search_target),
            search_text: search_text.clone(),
            required_tags,
            language: resolve_steam_language(
                query.language.as_deref(),
                accept_language,
                &search_cfg.default_language,
            ),
            days: sort_plan.days,
        };

        let page = match self.fetch_steam_page_cached(&request, ctx).await {
            Ok(page) => page,
            Err(
                err @ (SteamSearchError::Visibility(_) | SteamSearchError::VisibilityAborted(_)),
            ) => return Err(err.into()),
            Err(SteamSearchError::Unavailable(err)) => {
                if allow_fallback {
                    tracing::warn!(
                        error = %err,
                        "Steam CM search failed; falling back to local catalog index"
                    );
                    return self
                        .run_local_only(
                            &query,
                            exact_untyped_id,
                            SearchExecutionMode::CatalogFallback,
                        )
                        .await;
                }
                return Err(SearchServiceError::SteamUnavailable(format!(
                    "Steam 搜索暂不可用: {err}"
                ))
                .into());
            }
        };

        let mut items = self
            .apply_local_overlay(&query, ctx.app_id, &page.raw.outcomes, true)
            .await?;
        let mut seen = HashSet::with_capacity(items.len());
        items.retain(|item| seen.insert(item.workshop_id));

        if !allow_fallback {
            if let (Some(wid), Some(reason)) = (bare_long_exact_id, exact_lookup_unavailable) {
                if !items.iter().any(|item| item.workshop_id == wid) {
                    return Err(SearchServiceError::SteamUnavailable(format!(
                        "Steam 精确查询暂不可用: {reason}"
                    ))
                    .into());
                }
            }
        }

        let raw_total = steam_total(&page.raw);
        let mut total = if pagination.page == 1 && raw_total <= u64::from(pagination.size) {
            items.len() as u64
        } else {
            raw_total
        };

        if let Some(exact) = exact_item {
            if !items
                .iter()
                .any(|item| item.workshop_id == exact.workshop_id)
            {
                items.insert(0, exact);
                items.truncate(pagination.size as usize);
                if raw_total < u64::from(pagination.size) {
                    total = total.saturating_add(1);
                } else {
                    total = total.max(items.len() as u64);
                }
            }
        }

        let mut output = pagination.output(items, total, SearchExecutionMode::Steam);
        output.steam_ranked = true;
        self.finish_search_with_current_restrictions(
            output,
            &query,
            exact_untyped_id,
            ctx,
            allow_fallback,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn search_direct_exact(
        self: &Arc<Self>,
        query: &SearchQuery,
        wid: WorkshopId,
        exact_untyped_id: Option<WorkshopId>,
        pagination: Pagination,
        ctx: SteamFetchCtx,
        sync: &SyncSection,
        allow_fallback: bool,
    ) -> anyhow::Result<CatalogSearchOutput> {
        match self.lookup_exact(wid, ctx, sync, allow_fallback).await? {
            ExactLookup::ReadThroughDisabled => {
                if allow_fallback {
                    self.run_local_only(query, exact_untyped_id, SearchExecutionMode::Catalog)
                        .await
                } else {
                    Err(SearchServiceError::SteamUnavailable(
                        "服务端已关闭 Steam 穿透查询 (sync.enable_read_through = false)，请改用 catalog 搜索源"
                            .to_owned(),
                    )
                    .into())
                }
            }
            ExactLookup::Indexed => {
                let matched = self
                    .load_exact_match(query, ctx.app_id, None, Some(wid))
                    .await?;
                let items: Vec<_> = matched.into_iter().collect();
                let total = items.len() as u64;
                let items = items.into_iter().skip(pagination.offset).collect();
                self.finish_search_with_current_restrictions(
                    pagination.output(items, total, SearchExecutionMode::Steam),
                    query,
                    exact_untyped_id,
                    ctx,
                    allow_fallback,
                )
                .await
            }
            ExactLookup::LocalRestricted => {
                self.finish_search_with_current_restrictions(
                    pagination.output(Vec::new(), 0, SearchExecutionMode::Steam),
                    query,
                    exact_untyped_id,
                    ctx,
                    allow_fallback,
                )
                .await
            }
            ExactLookup::Steam(observation) => {
                let items = self
                    .apply_local_overlay(query, ctx.app_id, observation.as_deref(), false)
                    .await?;
                let total = items.len() as u64;
                let items = items.into_iter().skip(pagination.offset).collect();
                self.finish_search_with_current_restrictions(
                    pagination.output(items, total, SearchExecutionMode::Steam),
                    query,
                    exact_untyped_id,
                    ctx,
                    allow_fallback,
                )
                .await
            }
            ExactLookup::Unavailable(reason) => {
                if allow_fallback {
                    self.run_local_only(
                        query,
                        exact_untyped_id,
                        SearchExecutionMode::CatalogFallback,
                    )
                    .await
                } else {
                    Err(SearchServiceError::SteamUnavailable(format!(
                        "Steam 精确查询暂不可用: {reason}"
                    ))
                    .into())
                }
            }
        }
    }

    async fn finish_search_with_current_restrictions(
        &self,
        output: CatalogSearchOutput,
        query: &SearchQuery,
        exact_untyped_id: Option<WorkshopId>,
        ctx: SteamFetchCtx,
        allow_fallback: bool,
    ) -> anyhow::Result<CatalogSearchOutput> {
        if ctx.restriction_generation == self.repo.search_restriction_generation() {
            return Ok(output);
        }
        if allow_fallback {
            self.run_local_only(
                query,
                exact_untyped_id,
                SearchExecutionMode::CatalogFallback,
            )
            .await
        } else {
            Err(SearchServiceError::SteamUnavailable(
                "Steam 搜索期间可见性缓存已刷新，请重试".to_owned(),
            )
            .into())
        }
    }

    async fn run_local_only(
        &self,
        query: &SearchQuery,
        exact_untyped_id: Option<WorkshopId>,
        mode: SearchExecutionMode,
    ) -> anyhow::Result<CatalogSearchOutput> {
        let query = query.clone();
        let resp = self
            .run_cancellable_local_search(
                self.local_search_queue_wait,
                self.local_search_timeout,
                move |r, cancel| {
                    r.search_cancellable_with_exact_untyped(&query, true, exact_untyped_id, cancel)
                },
            )
            .await?;
        Ok(CatalogSearchOutput::from_response(resp, mode))
    }
}
