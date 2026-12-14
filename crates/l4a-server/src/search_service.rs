use crate::config::{CatalogConfigStore, SyncSection};
use crate::db::{
    is_stale_steam_version, CatalogIndexPolicy, QueryAbortedError, QueryCancelToken, ServerRepo,
};
use crate::search;
use crate::sync::with_catalog_source;
use crate::upstream::{
    SteamSearchRequest, SteamSearchTarget, WorkshopObservation, WorkshopQueryPage,
    WorkshopUpstream, MATCHING_FILE_TYPE_COLLECTIONS, MATCHING_FILE_TYPE_ITEMS,
    QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE, QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
    QUERY_TYPE_RANKED_BY_TEXT_SEARCH, QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
    QUERY_TYPE_RANKED_BY_TREND, QUERY_TYPE_RANKED_BY_VOTE,
};
use chrono::Utc;
use l4a_protocol::{
    MetadataSource, SearchQuery, SearchResponse, SearchSource, WorkshopFetchOutcome,
    WorkshopFileType, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, Mutex, OnceCell, Semaphore};

const MAX_SEARCH_CACHE_ENTRIES: u64 = 512;
const MAX_INFLIGHT_SEARCHES: usize = 64;
const MAX_WARM_QUEUE_BATCHES: usize = 16;
const WARM_WRITE_CHUNK_SIZE: usize = 25;
const MAX_CONCURRENT_LOCAL_SEARCHES: usize = 4;
const MAX_CONCURRENT_VISIBILITY_WRITES: usize = 2;
const LOCAL_SEARCH_QUEUE_WAIT: Duration = Duration::from_secs(2);
const LOCAL_SEARCH_TIMEOUT: Duration = Duration::from_secs(5);
const VISIBILITY_WRITE_QUEUE_WAIT: Duration = Duration::from_secs(1);
const VISIBILITY_WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const ADMIN_SEARCH_TIMEOUT: Duration = Duration::from_secs(10);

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

struct SharedSteamPage {
    raw: WorkshopQueryPage,
    restriction_generation: u64,
    restrictions_outcome: OnceCell<Result<(), SteamSearchError>>,
}

#[derive(Clone)]
struct CachedSteamPage {
    page: Arc<SharedSteamPage>,
    cached_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SteamSortPlan {
    query_type: u32,
    days: Option<u32>,
}

#[derive(Clone, Copy)]
struct SteamFetchCtx {
    app_id: u32,
    cache_ttl: Duration,
    steam_timeout: Duration,
    deadline: Instant,
    cache_steam_results: bool,
    restriction_generation: u64,
}

#[derive(Debug, Clone, thiserror::Error)]
enum SteamSearchError {
    #[error("{0}")]
    Unavailable(String),
    #[error("保存 Steam 可见性失败: {0}")]
    Visibility(String),
    #[error("{0}")]
    VisibilityAborted(#[from] QueryAbortedError),
}

enum ExactLookup {
    Indexed,
    ReadThroughDisabled,
    LocalRestricted,
    Steam(Option<Arc<WorkshopObservation>>),
    Unavailable(String),
}

#[derive(Clone, Copy)]
struct Pagination {
    page: u32,
    size: u32,
    offset: usize,
}

impl Pagination {
    fn new(query: &SearchQuery) -> Self {
        let page = query.page.max(1);
        let size = query.page_size.clamp(1, 100);
        let offset = usize::try_from(u64::from(page - 1) * u64::from(size)).unwrap_or(usize::MAX);
        Self { page, size, offset }
    }

    fn output(
        self,
        items: Vec<WorkshopItemRecord>,
        total: u64,
        mode: SearchExecutionMode,
    ) -> CatalogSearchOutput {
        CatalogSearchOutput {
            response: SearchResponse {
                items: items.into_iter().map(with_catalog_source).collect(),
                total,
                page: self.page,
                page_size: self.size,
                source: MetadataSource::CatalogServer,
            },
            mode,
            steam_ranked: false,
        }
    }
}

type SharedPageResult = Result<Arc<SharedSteamPage>, SteamSearchError>;
type SharedExactResult = Result<Option<Arc<WorkshopObservation>>, SteamSearchError>;

struct WarmBatch {
    observations: Vec<WorkshopObservation>,
    policy: CatalogIndexPolicy,
    restriction_generation: u64,
}

#[derive(Default)]
struct InflightSearchState {
    next_inflight_id: u64,
    inflight: HashMap<SteamSearchRequest, (u64, broadcast::Receiver<SharedPageResult>)>,
    inflight_exact: HashMap<WorkshopId, (u64, broadcast::Receiver<SharedExactResult>)>,
}

impl InflightSearchState {
    fn next_id(&mut self) -> u64 {
        self.next_inflight_id = self.next_inflight_id.wrapping_add(1);
        self.next_inflight_id
    }

    fn remove_inflight_if_matches(&mut self, key: &SteamSearchRequest, id: u64) {
        if self
            .inflight
            .get(key)
            .is_some_and(|(cur_id, _)| *cur_id == id)
        {
            self.inflight.remove(key);
        }
    }

    fn remove_inflight_exact_if_matches(&mut self, key: &WorkshopId, id: u64) {
        if self
            .inflight_exact
            .get(key)
            .is_some_and(|(cur_id, _)| *cur_id == id)
        {
            self.inflight_exact.remove(key);
        }
    }
}

struct PageInflightGuard {
    state: Arc<Mutex<InflightSearchState>>,
    entry: Option<(SteamSearchRequest, u64)>,
}

impl PageInflightGuard {
    fn id(&self) -> Option<u64> {
        self.entry.as_ref().map(|(_, id)| *id)
    }

    fn disarm(&mut self) {
        self.entry = None;
    }
}

impl Drop for PageInflightGuard {
    fn drop(&mut self) {
        let Some((key, id)) = self.entry.take() else {
            return;
        };
        if let Ok(mut guard) = self.state.try_lock() {
            guard.remove_inflight_if_matches(&key, id);
        } else if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let state = Arc::clone(&self.state);
            handle.spawn(async move {
                state.lock().await.remove_inflight_if_matches(&key, id);
            });
        }
    }
}

struct ExactInflightGuard {
    state: Arc<Mutex<InflightSearchState>>,
    entry: Option<(WorkshopId, u64)>,
}

impl ExactInflightGuard {
    fn id(&self) -> Option<u64> {
        self.entry.as_ref().map(|(_, id)| *id)
    }

    fn disarm(&mut self) {
        self.entry = None;
    }
}

impl Drop for ExactInflightGuard {
    fn drop(&mut self) {
        let Some((key, id)) = self.entry.take() else {
            return;
        };
        if let Ok(mut guard) = self.state.try_lock() {
            guard.remove_inflight_exact_if_matches(&key, id);
        } else if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let state = Arc::clone(&self.state);
            handle.spawn(async move {
                state
                    .lock()
                    .await
                    .remove_inflight_exact_if_matches(&key, id);
            });
        }
    }
}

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
    inflight_state: Arc<Mutex<InflightSearchState>>,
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
            inflight_state: Arc::new(Mutex::new(InflightSearchState::default())),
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

    async fn load_exact_match(
        &self,
        query: &SearchQuery,
        app_id: u32,
        observation: Option<&WorkshopObservation>,
        indexed_id: Option<WorkshopId>,
    ) -> anyhow::Result<Option<WorkshopItemRecord>> {
        if let Some(observation) = observation {
            return Ok(self
                .apply_local_overlay(query, app_id, [observation], false)
                .await?
                .pop());
        }
        let Some(wid) = indexed_id else {
            return Ok(None);
        };
        let stored = self.db_call(move |repo| repo.get_item(wid)).await?;
        Ok(stored
            .filter(|meta| {
                meta.is_in_public_catalog()
                    && meta.record.status == WorkshopItemStatus::Active
                    && (meta.is_admin_override || meta.consumer_appid.is_none_or(|id| id == app_id))
                    && matches_filters(&meta.record, query, true)
            })
            .map(|meta| meta.record))
    }

    async fn lookup_exact(
        self: &Arc<Self>,
        wid: WorkshopId,
        ctx: SteamFetchCtx,
        sync: &SyncSection,
        allow_fallback: bool,
    ) -> anyhow::Result<ExactLookup> {
        if !sync.enable_read_through {
            return Ok(ExactLookup::ReadThroughDisabled);
        }
        let stored = self.db_call(move |r| r.get_item(wid)).await?;
        if let Some(meta) = stored {
            if meta.is_admin_override {
                return Ok(
                    if meta.is_in_public_catalog()
                        && meta.record.status == WorkshopItemStatus::Active
                    {
                        ExactLookup::Indexed
                    } else {
                        ExactLookup::LocalRestricted
                    },
                );
            }
            if meta.record.status == WorkshopItemStatus::PrivateOrUnavailable
                || meta.is_listed == Some(false)
            {
                return Ok(ExactLookup::LocalRestricted);
            }
            let age_secs = (Utc::now() - meta.last_verified_at).num_seconds().max(0) as u64;
            if meta.record.status == WorkshopItemStatus::Removed {
                if age_secs < sync.item_ttl_secs {
                    return Ok(ExactLookup::LocalRestricted);
                }
            } else if meta.record.status == WorkshopItemStatus::Active {
                if allow_fallback && meta.is_in_public_catalog() {
                    return Ok(ExactLookup::Indexed);
                }
                if age_secs < sync.item_ttl_secs {
                    if let Some(consumer_appid) =
                        meta.consumer_appid.filter(|_| meta.is_listed == Some(true))
                    {
                        return Ok(ExactLookup::Steam(Some(Arc::new(WorkshopObservation {
                            outcome: WorkshopFetchOutcome::Found { item: meta.record },
                            listed: true,
                            consumer_appid: Some(consumer_appid),
                        }))));
                    }
                }
            }
        }
        if self
            .repo
            .has_fresh_search_restriction(wid, sync.item_ttl_secs)
        {
            return Ok(ExactLookup::LocalRestricted);
        }

        match self.fetch_exact_singleflight(wid, ctx).await {
            Ok(observation) => Ok(ExactLookup::Steam(observation)),
            Err(SteamSearchError::Unavailable(err)) => {
                tracing::warn!(workshop_id = %wid, error = %err, "Steam CM exact-ID lookup failed");
                Ok(ExactLookup::Unavailable(err))
            }
            Err(
                err @ (SteamSearchError::Visibility(_) | SteamSearchError::VisibilityAborted(_)),
            ) => Err(err.into()),
        }
    }

    async fn fetch_exact_singleflight(
        self: &Arc<Self>,
        wid: WorkshopId,
        ctx: SteamFetchCtx,
    ) -> SharedExactResult {
        let wait_budget = remaining_timeout(ctx.deadline)
            .map_err(|err| SteamSearchError::Unavailable(err.to_string()))?;

        let mut rx = {
            let mut state = self.inflight_state.lock().await;
            if let Some((_, existing)) = state
                .inflight_exact
                .get(&wid)
                .filter(|(_, rx)| !rx.is_closed())
            {
                existing.resubscribe()
            } else {
                if state.inflight_exact.len() >= MAX_INFLIGHT_SEARCHES {
                    return Err(SteamSearchError::Unavailable(
                        "Steam CM 精确检索并发已达上限".to_owned(),
                    ));
                }
                let (tx, rx) = broadcast::channel(1);
                let inflight_id = state.next_id();
                state
                    .inflight_exact
                    .insert(wid, (inflight_id, rx.resubscribe()));
                let svc = Arc::clone(self);
                let inflight_state = Arc::clone(&self.inflight_state);
                tokio::spawn(async move {
                    let mut guard = ExactInflightGuard {
                        state: inflight_state,
                        entry: Some((wid, inflight_id)),
                    };
                    let fetch_result = match tokio::time::timeout(
                        ctx.steam_timeout,
                        svc.execute_exact_rpc(wid, &tx, &mut guard),
                    )
                    .await
                    {
                        Ok(Some(res)) => res,
                        Ok(None) => return,
                        Err(_) => Err(SteamSearchError::Unavailable(
                            "精确 ID Steam CM 检索超时".into(),
                        )),
                    };

                    let final_result: SharedExactResult = match fetch_result {
                        Ok(mut observations) => {
                            observations.retain(|obs| obs.outcome.workshop_id() == wid);
                            match svc
                                .persist_confirmed_restrictions(&observations, ctx.app_id)
                                .await
                            {
                                Ok(()) => {
                                    if ctx.cache_steam_results {
                                        svc.warm_public_results(
                                            &observations,
                                            ctx.app_id,
                                            0,
                                            ctx.restriction_generation,
                                        );
                                    }
                                    Ok(observations.into_iter().next().map(Arc::new))
                                }
                                Err(err) => Err(err),
                            }
                        }
                        Err(err) => Err(err),
                    };

                    {
                        let mut state = svc.inflight_state.lock().await;
                        let final_result = final_result.and_then(|observation| {
                            if ctx.restriction_generation
                                != svc.repo.search_restriction_generation()
                            {
                                return Err(search_restrictions_changed());
                            }
                            Ok(observation)
                        });
                        state.remove_inflight_exact_if_matches(&wid, inflight_id);
                        guard.disarm();
                        let _ = tx.send(final_result);
                    }
                });
                rx
            }
        };

        tokio::time::timeout(wait_budget, rx.recv())
            .await
            .map_err(|_| SteamSearchError::Unavailable("精确 ID Steam CM 检索等待超时".into()))?
            .map_err(|err| {
                SteamSearchError::Unavailable(format!("Steam CM 精确检索并发通道异常: {err}"))
            })?
    }

    async fn execute_exact_rpc(
        &self,
        wid: WorkshopId,
        tx: &broadcast::Sender<SharedExactResult>,
        guard: &mut ExactInflightGuard,
    ) -> Option<Result<Vec<WorkshopObservation>, SteamSearchError>> {
        if self.abort_exact_if_abandoned(wid, tx, guard).await {
            return None;
        }
        let Ok(permit) = self.steam_rpc_gate.acquire().await else {
            return Some(Err(SteamSearchError::Unavailable(
                "Steam CM 并发闸门已关闭".to_owned(),
            )));
        };
        if self.abort_exact_if_abandoned(wid, tx, guard).await {
            return None;
        }
        let res = self.upstream.fetch_details(&[wid]).await;
        drop(permit);
        Some(res.map_err(|err| SteamSearchError::Unavailable(err.to_string())))
    }

    async fn abort_exact_if_abandoned(
        &self,
        wid: WorkshopId,
        tx: &broadcast::Sender<SharedExactResult>,
        guard: &mut ExactInflightGuard,
    ) -> bool {
        if tx.receiver_count() > 1 {
            return false;
        }
        let mut state = self.inflight_state.lock().await;
        if tx.receiver_count() <= 1 {
            if let Some(id) = guard.id() {
                state.remove_inflight_exact_if_matches(&wid, id);
            }
            guard.disarm();
            return true;
        }
        false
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
        Ok(CatalogSearchOutput {
            response: normalize_response(resp),
            mode,
            steam_ranked: false,
        })
    }

    async fn apply_local_overlay<'a>(
        &self,
        query: &SearchQuery,
        app_id: u32,
        observations: impl IntoIterator<Item = &'a WorkshopObservation>,
        steam_enforced_tags: bool,
    ) -> anyhow::Result<Vec<WorkshopItemRecord>> {
        let obs_list: Vec<&WorkshopObservation> = observations.into_iter().collect();
        if obs_list.is_empty() {
            return Ok(Vec::new());
        }

        let ids: Vec<WorkshopId> = obs_list
            .iter()
            .map(|obs| obs.outcome.workshop_id())
            .collect();
        let (meta_map, markers) = self
            .db_call(move |repo| {
                // A restriction can move from memory to SQLite. Read memory first so the
                // overlay still sees the restriction if the row is inserted in between.
                let markers = repo.search_restrictions(&ids);
                Ok((repo.get_overlay_batch(&ids)?, markers))
            })
            .await?;

        let mut items = Vec::with_capacity(obs_list.len());
        for obs in obs_list {
            let wid = obs.outcome.workshop_id();
            let meta = meta_map.get(&wid);
            if let Some(meta) = meta.filter(|meta| meta.is_admin_override) {
                if !meta.is_in_public_catalog() || meta.status != WorkshopItemStatus::Active {
                    continue;
                }
                if let Some(record) = meta
                    .override_record
                    .as_ref()
                    .filter(|record| matches_filters(record, query, true))
                {
                    items.push(record.clone());
                }
                continue;
            }

            let local_restriction = meta.filter(|meta| {
                matches!(
                    meta.status,
                    WorkshopItemStatus::PrivateOrUnavailable | WorkshopItemStatus::Removed
                ) || meta.is_listed == Some(false)
            });
            let marker = markers.get(&wid).filter(|marker| {
                meta.is_none_or(|meta| {
                    marker.observed_at > meta.visibility_verified_at
                        || is_stale_steam_version(marker.steam_version, meta.steam_version)
                })
            });

            if !is_public_active_for_app(obs, app_id) {
                continue;
            }
            let WorkshopFetchOutcome::Found { item } = &obs.outcome else {
                continue;
            };
            if !matches_filters(item, query, !steam_enforced_tags) {
                continue;
            }

            if local_restriction.is_some_and(|meta| {
                meta.visibility_verified_at >= item.fetched_at
                    || is_stale_steam_version(meta.steam_version, item.time_updated)
            }) || marker.is_some_and(|marker| {
                marker.observed_at >= item.fetched_at
                    || is_stale_steam_version(marker.steam_version, item.time_updated)
            }) {
                continue;
            }
            let mut item = item.clone();
            if item.creator_name.is_none() {
                item.creator_name = meta.and_then(|meta| meta.creator_name.clone());
            }
            items.push(item);
        }
        Ok(items)
    }

    fn lookup_cached_page(
        &self,
        request: &SteamSearchRequest,
        ctx: SteamFetchCtx,
    ) -> Option<Arc<SharedSteamPage>> {
        if ctx.cache_ttl.is_zero() {
            return None;
        }
        let entry = self.page_cache.get(request)?;
        if entry.cached_at.elapsed() < ctx.cache_ttl
            && entry.page.restriction_generation == ctx.restriction_generation
        {
            return Some(entry.page);
        }
        self.invalidate_cached_page_if_same(request, &entry.page);
        None
    }

    fn invalidate_cached_page_if_same(
        &self,
        request: &SteamSearchRequest,
        page: &Arc<SharedSteamPage>,
    ) {
        self.page_cache
            .entry_by_ref(request)
            .and_compute_with(|maybe_entry| match maybe_entry {
                Some(cur) if Arc::ptr_eq(&cur.value().page, page) => moka::ops::compute::Op::Remove,
                _ => moka::ops::compute::Op::Nop,
            });
    }

    async fn fetch_steam_page_cached(
        self: &Arc<Self>,
        request: &SteamSearchRequest,
        ctx: SteamFetchCtx,
    ) -> SharedPageResult {
        let wait_budget = remaining_timeout(ctx.deadline)
            .map_err(|err| SteamSearchError::Unavailable(err.to_string()))?;

        if let Some(page) = self.lookup_cached_page(request, ctx) {
            self.save_page_restrictions(request, &page, ctx.app_id)
                .await?;
            return Ok(page);
        }

        let mut rx = {
            let mut state = self.inflight_state.lock().await;
            if let Some(page) = self.lookup_cached_page(request, ctx) {
                drop(state);
                self.save_page_restrictions(request, &page, ctx.app_id)
                    .await?;
                return Ok(page);
            }

            if let Some((_, existing)) = state
                .inflight
                .get(request)
                .filter(|(_, rx)| !rx.is_closed())
            {
                existing.resubscribe()
            } else {
                if state.inflight.len() >= MAX_INFLIGHT_SEARCHES {
                    return Err(SteamSearchError::Unavailable(
                        "Steam CM 实时搜索并发已达上限".to_owned(),
                    ));
                }
                let (tx, rx) = broadcast::channel(1);
                let inflight_id = state.next_id();
                state
                    .inflight
                    .insert(request.clone(), (inflight_id, rx.resubscribe()));
                let svc = Arc::clone(self);
                let inflight_state = Arc::clone(&self.inflight_state);
                let req = request.clone();
                tokio::spawn(async move {
                    let mut guard = PageInflightGuard {
                        state: inflight_state,
                        entry: Some((req.clone(), inflight_id)),
                    };
                    let result = match tokio::time::timeout(
                        ctx.steam_timeout,
                        svc.execute_steam_page_rpc(
                            &req,
                            &tx,
                            &mut guard,
                            ctx.restriction_generation,
                        ),
                    )
                    .await
                    {
                        Ok(Some(res)) => res,
                        Ok(None) => return,
                        Err(_) => Err(SteamSearchError::Unavailable(
                            "Steam CM 实时搜索超时".to_owned(),
                        )),
                    };

                    {
                        let mut state = svc.inflight_state.lock().await;
                        if let Ok(page) = &result {
                            if !ctx.cache_ttl.is_zero()
                                && page.restriction_generation
                                    == svc.repo.search_restriction_generation()
                            {
                                svc.page_cache.insert(
                                    req.clone(),
                                    CachedSteamPage {
                                        page: Arc::clone(page),
                                        cached_at: Instant::now(),
                                    },
                                );
                            }
                        }
                        state.remove_inflight_if_matches(&req, inflight_id);
                        guard.disarm();
                        let _ = tx.send(result.clone());
                    }
                    // Save restrictions even if the original HTTP request has gone away.
                    if let Ok(page) = result {
                        match svc.save_page_restrictions(&req, &page, ctx.app_id).await {
                            Ok(()) if ctx.cache_steam_results => {
                                svc.warm_public_results(
                                    &page.raw.outcomes,
                                    ctx.app_id,
                                    req.language,
                                    page.restriction_generation,
                                );
                            }
                            Ok(()) => {}
                            Err(err) => {
                                tracing::error!(error = %err, "Failed to persist search result visibility")
                            }
                        }
                    }
                });
                rx
            }
        };

        let page = tokio::time::timeout(wait_budget, rx.recv())
            .await
            .map_err(|_| SteamSearchError::Unavailable("Steam CM 实时搜索等待超时".to_owned()))?
            .map_err(|err| {
                SteamSearchError::Unavailable(format!("Steam CM 搜索并发通道异常: {err}"))
            })??;
        self.save_page_restrictions(request, &page, ctx.app_id)
            .await?;
        if page.restriction_generation != ctx.restriction_generation {
            return Err(search_restrictions_changed());
        }
        Ok(page)
    }

    async fn execute_steam_page_rpc(
        &self,
        req: &SteamSearchRequest,
        tx: &broadcast::Sender<SharedPageResult>,
        guard: &mut PageInflightGuard,
        restriction_generation: u64,
    ) -> Option<SharedPageResult> {
        if self.abort_page_if_abandoned(req, tx, guard).await {
            return None;
        }
        let Ok(permit) = self.steam_rpc_gate.acquire().await else {
            return Some(Err(SteamSearchError::Unavailable(
                "Steam CM 并发闸门已关闭".to_owned(),
            )));
        };
        if self.abort_page_if_abandoned(req, tx, guard).await {
            return None;
        }
        let res = self.upstream.search_files(req).await;
        drop(permit);
        Some(
            res.map_err(|err| SteamSearchError::Unavailable(err.to_string()))
                .map(|raw| {
                    Arc::new(SharedSteamPage {
                        raw,
                        restriction_generation,
                        restrictions_outcome: OnceCell::new(),
                    })
                }),
        )
    }

    async fn abort_page_if_abandoned(
        &self,
        req: &SteamSearchRequest,
        tx: &broadcast::Sender<SharedPageResult>,
        guard: &mut PageInflightGuard,
    ) -> bool {
        if tx.receiver_count() > 1 {
            return false;
        }
        let mut state = self.inflight_state.lock().await;
        if tx.receiver_count() <= 1 {
            if let Some(id) = guard.id() {
                state.remove_inflight_if_matches(req, id);
            }
            guard.disarm();
            return true;
        }
        false
    }

    async fn save_page_restrictions(
        &self,
        request: &SteamSearchRequest,
        page: &Arc<SharedSteamPage>,
        app_id: u32,
    ) -> Result<(), SteamSearchError> {
        let outcome = page
            .restrictions_outcome
            .get_or_init(|| self.persist_confirmed_restrictions(&page.raw.outcomes, app_id))
            .await
            .clone();
        if outcome.is_err() {
            self.invalidate_cached_page_if_same(request, page);
        }
        outcome
    }

    async fn persist_confirmed_restrictions(
        &self,
        observations: &[WorkshopObservation],
        app_id: u32,
    ) -> Result<(), SteamSearchError> {
        let restricted: Vec<_> = observations
            .iter()
            .filter(|obs| {
                obs.consumer_appid.is_none_or(|id| id == app_id)
                    && match &obs.outcome {
                        WorkshopFetchOutcome::Found { item } => {
                            item.status == WorkshopItemStatus::PrivateOrUnavailable
                                || (item.status == WorkshopItemStatus::Active && !obs.listed)
                        }
                        WorkshopFetchOutcome::PrivateOrUnavailable { .. }
                        | WorkshopFetchOutcome::Removed { .. } => true,
                    }
            })
            .cloned()
            .collect();
        if restricted.is_empty() {
            return Ok(());
        }

        let permit = tokio::time::timeout(
            self.visibility_write_queue_wait,
            Arc::clone(&self.visibility_write_gate).acquire_owned(),
        )
        .await
        .map_err(|_| SteamSearchError::VisibilityAborted(QueryAbortedError::Busy))?
        .map_err(|_| SteamSearchError::VisibilityAborted(QueryAbortedError::Busy))?;

        let repo = Arc::clone(&self.repo);
        // Hold `permit` inside the blocking task until SQLite releases the writer lock so
        // stalled visibility writes cannot accumulate on the Tokio blocking pool.
        let handle = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            repo.persist_confirmed_restrictions(&restricted)
        });

        match tokio::time::timeout(self.visibility_write_timeout, handle).await {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(Ok(Err(err))) => Err(SteamSearchError::Visibility(err.to_string())),
            Ok(Err(join_err)) => Err(SteamSearchError::Visibility(join_err.to_string())),
            Err(_) => Err(SteamSearchError::VisibilityAborted(
                QueryAbortedError::Timeout,
            )),
        }
    }

    fn ensure_warm_worker(&self) {
        let rx = self.warm_rx.lock().unwrap().take();
        let Some(mut rx) = rx else {
            return;
        };
        let repo = Arc::clone(&self.repo);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                while let Some(batch) = rx.recv().await {
                    let policy = batch.policy;
                    let restriction_generation = batch.restriction_generation;
                    let mut remaining = batch.observations;
                    while !remaining.is_empty() {
                        let split_at = remaining.len().min(WARM_WRITE_CHUNK_SIZE);
                        let tail = remaining.split_off(split_at);
                        let chunk = remaining;
                        remaining = tail;
                        let res = repo
                            .warm_search_results(chunk, policy, restriction_generation)
                            .await;
                        if let Err(err) = res {
                            tracing::warn!(error = %err, "Failed to write Steam search warm cache");
                        }
                        if !remaining.is_empty() {
                            tokio::task::yield_now().await;
                        }
                    }
                }
            });
        }
    }

    fn warm_public_results(
        &self,
        observations: &[WorkshopObservation],
        app_id: u32,
        language: i32,
        restriction_generation: u64,
    ) {
        let observations: Vec<_> = observations
            .iter()
            .filter(|obs| is_public_active_for_app(obs, app_id))
            .cloned()
            .collect();
        if observations.is_empty() {
            return;
        }
        self.ensure_warm_worker();
        let policy = if language == 0 {
            CatalogIndexPolicy::RefreshUnindexedCache
        } else {
            CatalogIndexPolicy::InsertOnlyCache
        };
        if self
            .warm_tx
            .try_send(WarmBatch {
                observations,
                policy,
                restriction_generation,
            })
            .is_err()
        {
            tracing::debug!("Steam search warm cache queue full; skipping this warm-up batch");
        }
    }
}

fn remaining_timeout(deadline: Instant) -> anyhow::Result<Duration> {
    let now = Instant::now();
    if now >= deadline {
        anyhow::bail!("Steam CM 请求超出检索超时预算");
    }
    Ok(deadline - now)
}

fn steam_total(page: &WorkshopQueryPage) -> u64 {
    page.total.max(page.outcomes.len() as u64)
}

fn search_restrictions_changed() -> SteamSearchError {
    SteamSearchError::Unavailable("Steam CM 搜索期间可见性缓存已失效".to_owned())
}

fn normalize_response(mut resp: SearchResponse) -> SearchResponse {
    resp.items = resp.items.into_iter().map(with_catalog_source).collect();
    resp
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

fn steam_incompatible_reason(query: &SearchQuery, is_direct_exact: bool) -> Option<&'static str> {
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

fn resolve_sort_plan(sort: Option<&str>, has_query: bool) -> SteamSortPlan {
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

fn parsed_steam_target(raw: Option<&str>) -> Option<SteamSearchTarget> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("title" | "1") => Some(SteamSearchTarget::Title),
        Some("description" | "desc" | "2") => Some(SteamSearchTarget::Description),
        _ => None,
    }
}

fn is_public_active_for_app(obs: &WorkshopObservation, app_id: u32) -> bool {
    obs.listed
        && obs.consumer_appid.is_none_or(|cid| cid == app_id)
        && matches!(
            &obs.outcome,
            WorkshopFetchOutcome::Found { item } if item.status == WorkshopItemStatus::Active
        )
}

fn matches_filters(item: &WorkshopItemRecord, query: &SearchQuery, check_tag: bool) -> bool {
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

pub fn resolve_steam_language(
    query_lang: Option<&str>,
    accept_language: Option<&str>,
    default_lang: &str,
) -> i32 {
    if let Some(code) = query_lang.and_then(parse_steam_language_tag) {
        return code;
    }
    if let Some(code) = accept_language.and_then(parse_accept_language) {
        return code;
    }
    parse_steam_language_tag(default_lang).unwrap_or(0)
}

pub fn parse_accept_language(header: &str) -> Option<i32> {
    let mut candidates: Vec<(u32, usize, i32)> = Vec::new();
    for (idx, part) in header.split(',').enumerate() {
        let mut segments = part.split(';');
        let tag = segments.next().map(str::trim).unwrap_or("");
        if tag.is_empty() || tag == "*" {
            continue;
        }
        let mut q_milli: u32 = 1000;
        for param in segments {
            let trimmed = param.trim();
            if let Some(val) = trimmed
                .strip_prefix("q=")
                .or_else(|| trimmed.strip_prefix("Q="))
            {
                if let Ok(parsed) = val.trim().parse::<f32>() {
                    if parsed.is_finite() {
                        q_milli = (parsed.clamp(0.0, 1.0) * 1000.0).round() as u32;
                    }
                }
            }
        }
        if q_milli == 0 {
            continue;
        }
        if let Some(lang) = parse_steam_language_tag(tag) {
            candidates.push((q_milli, idx, lang));
        }
    }
    candidates.sort_by_key(|&(q, idx, _)| (Reverse(q), idx));
    candidates.first().map(|&(_, _, lang)| lang)
}

pub fn parse_steam_language_tag(raw: &str) -> Option<i32> {
    let normalized = raw.trim().to_ascii_lowercase().replace('_', "-");
    if normalized.is_empty() {
        return None;
    }
    if let Some(exact) = match normalized.as_str() {
        "en" | "english" => Some(0),
        "de" | "german" => Some(1),
        "fr" | "french" => Some(2),
        "it" | "italian" => Some(3),
        "ko" | "kr" | "koreana" | "korean" => Some(4),
        "es-419" | "es-mx" | "es-ar" | "es-cl" | "es-co" | "es-pe" | "latam" => Some(27),
        "es" | "spanish" => Some(5),
        "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant" | "tchinese" => Some(7),
        "zh" | "zh-cn" | "zh-sg" | "zh-hans" | "schinese" => Some(6),
        "ru" | "russian" => Some(8),
        "th" | "thai" => Some(9),
        "ja" | "jp" | "japanese" => Some(10),
        "pt-br" | "brazilian" => Some(22),
        "pt" | "portuguese" => Some(11),
        "pl" | "polish" => Some(12),
        "da" | "danish" => Some(13),
        "nl" | "dutch" => Some(14),
        "fi" | "finnish" => Some(15),
        "no" | "nb" | "nn" | "norwegian" => Some(16),
        "sv" | "swedish" => Some(17),
        "hu" | "hungarian" => Some(18),
        "cs" | "czech" => Some(19),
        "ro" | "romanian" => Some(20),
        "tr" | "turkish" => Some(21),
        "bg" | "bulgarian" => Some(23),
        "el" | "greek" => Some(24),
        "uk" | "ukrainian" => Some(26),
        "vi" | "vietnamese" => Some(28),
        "id" | "indonesian" => Some(30),
        _ => None,
    } {
        return Some(exact);
    }

    let mut parts = normalized.split('-');
    let base = parts.next().unwrap_or("");
    if base == "zh" {
        let subtags: Vec<&str> = parts.collect();
        if subtags.contains(&"hans") {
            return Some(6);
        }
        if subtags
            .iter()
            .any(|s| matches!(*s, "hant" | "tw" | "hk" | "mo"))
        {
            return Some(7);
        }
        return Some(6);
    }

    match base {
        "en" => Some(0),
        "de" => Some(1),
        "fr" => Some(2),
        "it" => Some(3),
        "ko" => Some(4),
        "es" => Some(5),
        "ru" => Some(8),
        "th" => Some(9),
        "ja" => Some(10),
        "pt" => Some(11),
        "pl" => Some(12),
        "da" => Some(13),
        "nl" => Some(14),
        "fi" => Some(15),
        "no" | "nb" | "nn" => Some(16),
        "sv" => Some(17),
        "hu" => Some(18),
        "cs" => Some(19),
        "ro" => Some(20),
        "tr" => Some(21),
        "bg" => Some(23),
        "el" => Some(24),
        "uk" => Some(26),
        "vi" => Some(28),
        "id" => Some(30),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    #[test]
    fn resolves_steam_language_from_query_accept_header_and_default() {
        assert_eq!(parse_steam_language_tag("en"), Some(0));
        assert_eq!(parse_steam_language_tag("en-US"), Some(0));
        assert_eq!(parse_steam_language_tag("en-HK"), Some(0));
        assert_eq!(parse_steam_language_tag("en-TW"), Some(0));
        assert_eq!(parse_steam_language_tag("pt-MO"), Some(11));
        assert_eq!(parse_steam_language_tag("zh"), Some(6));
        assert_eq!(parse_steam_language_tag("zh-CN"), Some(6));
        assert_eq!(parse_steam_language_tag("zh-Hans-HK"), Some(6));
        assert_eq!(parse_steam_language_tag("schinese"), Some(6));
        assert_eq!(parse_steam_language_tag("zh-TW"), Some(7));
        assert_eq!(parse_steam_language_tag("zh-Hant"), Some(7));
        assert_eq!(parse_steam_language_tag("zh-Hant-US"), Some(7));
        assert_eq!(parse_steam_language_tag("zh_HK"), Some(7));
        assert_eq!(parse_steam_language_tag("tchinese"), Some(7));
        assert_eq!(parse_steam_language_tag("ja"), Some(10));
        assert_eq!(parse_steam_language_tag("ko"), Some(4));
        assert_eq!(parse_steam_language_tag("ru"), Some(8));
        assert_eq!(parse_steam_language_tag("pt-BR"), Some(22));
        assert_eq!(parse_steam_language_tag("es-419"), Some(27));
        assert_eq!(parse_steam_language_tag("uk"), Some(26));
        assert_eq!(parse_steam_language_tag("ukrainian"), Some(26));
        assert_eq!(resolve_steam_language(Some("uk-UA"), None, "english"), 26);
        assert_eq!(
            resolve_steam_language(None, Some("uk-UA,en;q=0.8"), "english"),
            26
        );

        assert_eq!(
            resolve_steam_language(Some("zh-CN"), Some("en-US,en;q=0.9"), "english"),
            6
        );
        assert_eq!(
            resolve_steam_language(None, Some("en-US;q=0.5, zh-TW;q=0.9, ja;q=0.8"), "english"),
            7
        );
        assert_eq!(
            resolve_steam_language(None, Some("xx-INVALID"), "schinese"),
            6
        );
        assert_eq!(resolve_steam_language(None, None, "unknown"), 0);
    }

    #[test]
    fn maps_search_targets_and_sort_plans() {
        assert_eq!(parsed_steam_target(None), None);
        assert_eq!(parsed_steam_target(Some("all")), None);
        assert_eq!(
            parsed_steam_target(Some("title")),
            Some(SteamSearchTarget::Title)
        );
        assert_eq!(
            parsed_steam_target(Some("1")),
            Some(SteamSearchTarget::Title)
        );
        assert_eq!(
            parsed_steam_target(Some("description")),
            Some(SteamSearchTarget::Description)
        );
        assert_eq!(
            parsed_steam_target(Some("2")),
            Some(SteamSearchTarget::Description)
        );

        let text_rel = resolve_sort_plan(None, true);
        assert_eq!(text_rel.query_type, QUERY_TYPE_RANKED_BY_TEXT_SEARCH);
        assert_eq!(text_rel.days, None);

        let browse_rel = resolve_sort_plan(None, false);
        assert_eq!(
            browse_rel.query_type,
            QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS
        );

        let trend = resolve_sort_plan(Some("trend"), true);
        assert_eq!(trend.query_type, QUERY_TYPE_RANKED_BY_TREND);
        assert_eq!(trend.days, Some(7));

        let toprated = resolve_sort_plan(Some("toprated"), false);
        assert_eq!(toprated.query_type, QUERY_TYPE_RANKED_BY_VOTE);

        let updated = resolve_sort_plan(Some("updated"), true);
        assert_eq!(updated.query_type, QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE);

        let newest = resolve_sort_plan(Some("newest"), false);
        assert_eq!(newest.query_type, QUERY_TYPE_RANKED_BY_PUBLICATION_DATE);
    }

    fn unit_sample_item(id: u64, title: &str) -> WorkshopItemRecord {
        WorkshopItemRecord {
            workshop_id: WorkshopId(id),
            file_type: WorkshopFileType::Item,
            status: WorkshopItemStatus::Active,
            title: title.to_string(),
            description: Some(format!("Description for {title}")),
            creator_steam_id: None,
            creator_name: None,
            preview_url: None,
            previews: Vec::new(),
            file_url: Some(format!("https://cdn.steamusercontent.com/ugc/{id}.vpk")),
            file_size: Some(1024),
            time_created: Some(1_700_000_000),
            time_updated: Some(1_700_000_100),
            tags: vec!["Campaigns".to_string()],
            dependencies: Vec::new(),
            collection_children: Vec::new(),
            subscriptions: Some(100),
            favorites: Some(10),
            source: MetadataSource::SteamKit,
            fetched_at: Utc::now(),
        }
    }

    #[tokio::test]
    async fn search_warming_waits_for_a_reader_without_reserving_the_writer() {
        use std::future::{poll_fn, Future};
        use std::task::Poll;

        let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
        let reader = repo.read_gate().acquire().await.unwrap();
        let item = unit_sample_item(7_900, "Warm cache test");
        let wid = item.workshop_id;
        let mut warming = Box::pin(repo.warm_search_results(
            vec![WorkshopFetchOutcome::Found { item }.into()],
            CatalogIndexPolicy::RefreshUnindexedCache,
            repo.search_restriction_generation(),
        ));
        let waiting = poll_fn(|cx| Poll::Ready(warming.as_mut().poll(cx).is_pending())).await;
        assert!(waiting);

        tokio::time::timeout(
            Duration::from_secs(2),
            repo.write_async(|repo| repo.set_sync_state("test_write", "complete")),
        )
        .await
        .unwrap()
        .unwrap();
        drop(reader);
        warming.await.unwrap();
        assert!(repo.get_item(wid).unwrap().is_some());
    }

    #[tokio::test]
    async fn cached_steam_page_hit_does_not_retrigger_cache_warming() {
        use crate::config::CatalogConfig;
        use crate::upstream::MockWorkshopUpstream;

        let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
        let config_store = Arc::new(CatalogConfigStore::new(None, CatalogConfig::default()));
        let upstream = Arc::new(MockWorkshopUpstream::new());
        upstream.insert_search_page(
            SteamSearchRequest {
                query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
                file_type: MATCHING_FILE_TYPE_ITEMS,
                page: 1,
                num_per_page: 30,
                search_text: Some("WarmOnce".to_string()),
                required_tags: Vec::new(),
                language: 0,
                days: None,
                search_text_target: None,
            },
            WorkshopQueryPage {
                total: 1,
                next_cursor: None,
                outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                    item: unit_sample_item(7901, "WarmOnce Map"),
                })],
            },
        );

        let svc = Arc::new(CatalogSearchService::new(
            config_store,
            repo.clone(),
            upstream.clone(),
        ));
        let query = SearchQuery {
            query: Some("WarmOnce".to_string()),
            language: Some("en".to_string()),
            ..Default::default()
        };

        let first = svc.search(&query, None).await.unwrap();
        assert_eq!(first.mode, SearchExecutionMode::Steam);
        assert_eq!(first.response.total, 1);

        tokio::time::timeout(Duration::from_secs(2), async {
            while repo.get_item(WorkshopId(7901)).unwrap().is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();

        repo.with_transaction(|tx| {
            tx.execute("DELETE FROM workshop_items WHERE workshop_id = 7901", [])?;
            Ok(())
        })
        .unwrap();

        let second = svc.search(&query, None).await.unwrap();
        assert_eq!(second.response.total, 1);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(repo.get_item(WorkshopId(7901)).unwrap().is_none());
        assert_eq!(upstream.recorded_searches().len(), 1);
    }

    #[test]
    fn insert_only_cache_skips_existing_rows_atomically() {
        let repo = ServerRepo::open_in_memory().unwrap();
        let mut canonical = unit_sample_item(7902, "English Canonical");
        canonical.description = Some("Full English Description".to_string());
        repo.upsert_item(&canonical, false, true).unwrap();

        let mut localized = unit_sample_item(7902, "中文译名");
        localized.fetched_at = Utc::now() + chrono::Duration::seconds(60);
        let fresh = unit_sample_item(7903, "新入库条目");

        repo.apply_upstream_outcomes_with_policy(
            &[
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: localized }),
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: fresh }),
            ],
            CatalogIndexPolicy::InsertOnlyCache,
        )
        .unwrap();

        let kept = repo.get_item(WorkshopId(7902)).unwrap().unwrap();
        assert_eq!(kept.record.title, "English Canonical");
        assert!(kept.is_in_public_catalog());

        let inserted = repo.get_item(WorkshopId(7903)).unwrap().unwrap();
        assert_eq!(inserted.record.title, "新入库条目");
        assert!(!inserted.is_in_public_catalog());
    }

    #[tokio::test]
    async fn evicting_search_restrictions_invalidates_cached_pages_and_queued_warming() {
        use crate::config::CatalogConfig;
        use crate::db::MAX_NEGATIVE_CACHE_ENTRIES;
        use crate::upstream::MockWorkshopUpstream;

        let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
        let mut cfg = CatalogConfig::default();
        cfg.search.cache_steam_results = false;
        let config_store = Arc::new(CatalogConfigStore::new(None, cfg));
        let upstream = Arc::new(MockWorkshopUpstream::new());
        let svc = Arc::new(CatalogSearchService::new(
            config_store,
            repo.clone(),
            upstream.clone(),
        ));
        let now = Utc::now();
        let mut item = unit_sample_item(80000, "Once visible item");
        item.fetched_at = now - chrono::Duration::seconds(2);
        let wid = item.workshop_id;
        let public: WorkshopObservation = WorkshopFetchOutcome::Found { item }.into();
        let private: WorkshopObservation = WorkshopFetchOutcome::PrivateOrUnavailable {
            workshop_id: wid,
            source: MetadataSource::SteamKit,
            observed_at: now - chrono::Duration::seconds(1),
            reason: None,
        }
        .into();
        let query = SearchQuery {
            query: Some("Once visible".into()),
            ..Default::default()
        };
        let request = SteamSearchRequest {
            query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            file_type: MATCHING_FILE_TYPE_ITEMS,
            page: 1,
            num_per_page: query.page_size,
            search_text: query.query.clone(),
            required_tags: Vec::new(),
            language: 0,
            days: None,
            search_text_target: None,
        };
        upstream.insert_search_page(
            request.clone(),
            WorkshopQueryPage {
                total: 1,
                next_cursor: None,
                outcomes: vec![public.clone()],
            },
        );
        let generation = repo.search_restriction_generation();
        assert_eq!(
            svc.search(&query, None).await.unwrap().response.items.len(),
            1
        );
        repo.apply_upstream_outcomes(std::slice::from_ref(&private))
            .unwrap();
        assert!(svc
            .search(&query, None)
            .await
            .unwrap()
            .response
            .items
            .is_empty());
        assert_eq!(upstream.recorded_searches().len(), 1);

        let misses: Vec<_> = (1..=MAX_NEGATIVE_CACHE_ENTRIES)
            .map(|id| {
                WorkshopFetchOutcome::Removed {
                    workshop_id: WorkshopId(id as u64),
                    source: MetadataSource::SteamKit,
                    observed_at: now,
                    reason: None,
                }
                .into()
            })
            .collect();
        repo.apply_upstream_outcomes(&misses).unwrap();
        assert!(!repo.has_fresh_search_restriction(wid, 60));
        assert!(repo.get_item(wid).unwrap().is_none());
        repo.warm_search_results(
            vec![public],
            CatalogIndexPolicy::RefreshUnindexedCache,
            generation,
        )
        .await
        .unwrap();
        assert!(repo.get_item(wid).unwrap().is_none());

        upstream.insert_search_page(
            request,
            WorkshopQueryPage {
                total: 1,
                next_cursor: None,
                outcomes: vec![private],
            },
        );
        assert!(svc
            .search(&query, None)
            .await
            .unwrap()
            .response
            .items
            .is_empty());
        assert_eq!(upstream.recorded_searches().len(), 2);
    }

    #[tokio::test]
    async fn abandoned_queued_steam_search_skips_upstream_rpc() {
        use crate::config::CatalogConfig;
        use crate::upstream::MockWorkshopUpstream;
        use async_trait::async_trait;
        use l4a_protocol::{CatalogSteamStatus, SteamAuthFlowStatus};

        struct GatedUpstream {
            inner: Arc<MockWorkshopUpstream>,
            hold_entered: tokio::sync::Notify,
            hold_release: tokio::sync::Notify,
        }

        #[async_trait]
        impl WorkshopUpstream for GatedUpstream {
            async fn fetch_details(
                &self,
                ids: &[WorkshopId],
            ) -> anyhow::Result<Vec<WorkshopObservation>> {
                self.inner.fetch_details(ids).await
            }

            async fn query_files(
                &self,
                query_type: u32,
                file_type: u32,
                cursor: &str,
                num_per_page: u32,
            ) -> anyhow::Result<WorkshopQueryPage> {
                self.inner
                    .query_files(query_type, file_type, cursor, num_per_page)
                    .await
            }

            async fn search_files(
                &self,
                req: &SteamSearchRequest,
            ) -> anyhow::Result<WorkshopQueryPage> {
                if req.search_text.as_deref() == Some("HoldSlot") {
                    self.hold_entered.notify_one();
                    self.hold_release.notified().await;
                }
                self.inner.search_files(req).await
            }

            async fn status(&self) -> CatalogSteamStatus {
                self.inner.status().await
            }

            async fn reconnect(&self) -> anyhow::Result<CatalogSteamStatus> {
                self.inner.reconnect().await
            }

            async fn start_qr_auth(&self) -> anyhow::Result<SteamAuthFlowStatus> {
                self.inner.start_qr_auth().await
            }

            async fn start_credentials_auth(
                &self,
                account_name: String,
                password: String,
            ) -> anyhow::Result<SteamAuthFlowStatus> {
                self.inner
                    .start_credentials_auth(account_name, password)
                    .await
            }

            async fn submit_guard_code(
                &self,
                flow_id: &str,
                code: &str,
            ) -> anyhow::Result<SteamAuthFlowStatus> {
                self.inner.submit_guard_code(flow_id, code).await
            }

            async fn set_refresh_token(
                &self,
                account_name: String,
                refresh_token: String,
            ) -> anyhow::Result<CatalogSteamStatus> {
                self.inner
                    .set_refresh_token(account_name, refresh_token)
                    .await
            }

            async fn switch_anonymous(&self) -> anyhow::Result<CatalogSteamStatus> {
                self.inner.switch_anonymous().await
            }
        }

        let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
        let mut cfg = CatalogConfig::default();
        cfg.steam.request_concurrency = 1;
        cfg.search.cache_ttl_secs = 0;
        let config_store = Arc::new(CatalogConfigStore::new(None, cfg));
        let mock = Arc::new(MockWorkshopUpstream::new());
        for (idx, kw) in ["HoldSlot", "DropWhileQueued", "StillWaiting"]
            .into_iter()
            .enumerate()
        {
            mock.insert_search_page(
                SteamSearchRequest {
                    query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
                    file_type: MATCHING_FILE_TYPE_ITEMS,
                    page: 1,
                    num_per_page: 30,
                    search_text: Some(kw.to_string()),
                    required_tags: Vec::new(),
                    language: 0,
                    days: None,
                    search_text_target: None,
                },
                WorkshopQueryPage {
                    total: 1,
                    next_cursor: None,
                    outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                        item: unit_sample_item(8200 + idx as u64, kw),
                    })],
                },
            );
        }

        let gated = Arc::new(GatedUpstream {
            inner: mock.clone(),
            hold_entered: tokio::sync::Notify::new(),
            hold_release: tokio::sync::Notify::new(),
        });
        let svc = Arc::new(CatalogSearchService::new(config_store, repo, gated.clone()));

        let make_query = |kw: &str| SearchQuery {
            query: Some(kw.to_string()),
            language: Some("en".to_string()),
            ..Default::default()
        };

        let svc1 = Arc::clone(&svc);
        let q1 = make_query("HoldSlot");
        let hold_task = tokio::spawn(async move { svc1.search(&q1, None).await.unwrap() });
        gated.hold_entered.notified().await;

        let svc2 = Arc::clone(&svc);
        let q2 = make_query("DropWhileQueued");
        let drop_task = tokio::spawn(async move { svc2.search(&q2, None).await });

        let svc3 = Arc::clone(&svc);
        let q3 = make_query("StillWaiting");
        let wait_task = tokio::spawn(async move { svc3.search(&q3, None).await.unwrap() });

        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if svc.inflight_state.lock().await.inflight.len() == 3 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();

        drop_task.abort();
        let _ = drop_task.await;
        tokio::task::yield_now().await;

        gated.hold_release.notify_one();
        let out1 = hold_task.await.unwrap();
        let out3 = wait_task.await.unwrap();
        assert_eq!(out1.mode, SearchExecutionMode::Steam);
        assert_eq!(out3.mode, SearchExecutionMode::Steam);

        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if svc.inflight_state.lock().await.inflight.is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();

        let keywords: Vec<Option<String>> = mock
            .recorded_searches()
            .into_iter()
            .map(|r| r.search_text)
            .collect();
        assert!(keywords.contains(&Some("HoldSlot".to_string())));
        assert!(keywords.contains(&Some("StillWaiting".to_string())));
        assert!(
            !keywords.contains(&Some("DropWhileQueued".to_string())),
            "abandoned search should not have sent an upstream RPC: {keywords:?}"
        );
    }

    #[tokio::test]
    async fn stale_inflight_guard_drop_does_not_remove_replacement_entry() {
        let state = Arc::new(Mutex::new(InflightSearchState::default()));
        let req = SteamSearchRequest {
            query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            file_type: MATCHING_FILE_TYPE_ITEMS,
            page: 1,
            num_per_page: 30,
            search_text: Some("Replace".to_string()),
            required_tags: Vec::new(),
            language: 0,
            days: None,
            search_text_target: None,
        };
        let wid = WorkshopId(9901);

        let (_tx1, rx1) = broadcast::channel(1);
        let (_tx2, rx2) = broadcast::channel(1);
        let (_etx1, erx1) = broadcast::channel(1);
        let (_etx2, erx2) = broadcast::channel(1);

        let (id1, id2, eid1, eid2) = {
            let mut guard = state.lock().await;
            let id1 = guard.next_id();
            guard.inflight.insert(req.clone(), (id1, rx1));
            let id2 = guard.next_id();
            guard.inflight.insert(req.clone(), (id2, rx2));
            let eid1 = guard.next_id();
            guard.inflight_exact.insert(wid, (eid1, erx1));
            let eid2 = guard.next_id();
            guard.inflight_exact.insert(wid, (eid2, erx2));
            (id1, id2, eid1, eid2)
        };

        let lock_guard = state.lock().await;
        drop(PageInflightGuard {
            state: Arc::clone(&state),
            entry: Some((req.clone(), id1)),
        });
        drop(ExactInflightGuard {
            state: Arc::clone(&state),
            entry: Some((wid, eid1)),
        });
        drop(lock_guard);
        for _ in 0..4 {
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;

        let guard = state.lock().await;
        assert_eq!(guard.inflight.get(&req).map(|(id, _)| *id), Some(id2));
        assert_eq!(
            guard.inflight_exact.get(&wid).map(|(id, _)| *id),
            Some(eid2)
        );
    }

    #[tokio::test]
    async fn local_search_bulkhead_sheds_overload_fast_while_steam_stays_independent() {
        use crate::config::CatalogConfig;
        use crate::upstream::MockWorkshopUpstream;
        use crate::{build_router, ServerState};
        use axum::body::Body;
        use axum::http::{header::AUTHORIZATION, Request, StatusCode};
        use tower::ServiceExt;

        let dir = tempfile::tempdir().unwrap();
        let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
        repo.upsert_item(&unit_sample_item(8301, "Saturated Local"), false, true)
            .unwrap();

        let mut cfg = CatalogConfig::default();
        cfg.admin.password = "test-pw".to_string();
        let config_store = Arc::new(CatalogConfigStore::new(None, cfg));
        let upstream = Arc::new(MockWorkshopUpstream::new());
        upstream.insert_search_page(
            SteamSearchRequest {
                query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
                file_type: MATCHING_FILE_TYPE_ITEMS,
                page: 1,
                num_per_page: 30,
                search_text: Some("SteamSurvives".to_string()),
                required_tags: Vec::new(),
                language: 0,
                days: None,
                search_text_target: None,
            },
            WorkshopQueryPage {
                total: 1,
                next_cursor: None,
                outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                    item: unit_sample_item(8302, "SteamSurvives Map"),
                })],
            },
        );

        let mut svc =
            CatalogSearchService::new(config_store.clone(), repo.clone(), upstream.clone());
        svc.local_search_queue_wait = Duration::from_millis(50);
        svc.local_search_timeout = Duration::from_millis(200);
        let svc = Arc::new(svc);

        let mut held = Vec::new();
        let total_permits = svc.local_search_gate.available_permits();
        for _ in 0..total_permits {
            held.push(svc.local_search_gate.try_acquire().unwrap());
        }

        // 1. Local catalog search fails fast with QueryAbortedError::Busy instead of hanging.
        let started = Instant::now();
        let err = svc
            .search(
                &SearchQuery {
                    query: Some("Saturated".to_string()),
                    sort: Some("title".to_string()),
                    ..Default::default()
                },
                None,
            )
            .await
            .expect_err("saturated local search should return Busy");
        assert_eq!(
            err.downcast_ref::<QueryAbortedError>(),
            Some(&QueryAbortedError::Busy)
        );
        assert!(started.elapsed() < Duration::from_millis(1500));

        // 2. Pure Steam search does not depend on local FTS5 bulkhead permits at all.
        let steam = svc
            .search(
                &SearchQuery {
                    query: Some("SteamSurvives".to_string()),
                    language: Some("en".to_string()),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(steam.mode, SearchExecutionMode::Steam);
        assert_eq!(steam.response.total, 1);
        assert_eq!(steam.response.items[0].workshop_id, WorkshopId(8302));

        // 3. HTTP layer returns 503 for saturated public catalog search while admin search, /health & /items stay 200.
        let mut state =
            ServerState::with_components(config_store.clone(), repo.clone(), upstream.clone());
        let admin_token = state.auth.login("admin", "test-pw").unwrap().token;
        state.search = Arc::clone(&svc);
        let app = build_router(state);

        let search_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/search?q=Saturated&source=catalog")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(search_resp.status(), StatusCode::SERVICE_UNAVAILABLE);

        let admin_search_isolated_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/items/search?q=Saturated")
                    .header(AUTHORIZATION, format!("Bearer {admin_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(admin_search_isolated_resp.status(), StatusCode::OK);

        let (admin_entered_tx, admin_entered_rx) = tokio::sync::oneshot::channel();
        let (admin_release_tx, admin_release_rx) = tokio::sync::oneshot::channel();
        let repo_for_admin_hold = Arc::clone(&repo);
        let held_admin = tokio::spawn(async move {
            repo_for_admin_hold
                .read_admin_async(move |_r| {
                    let _ = admin_entered_tx.send(());
                    let _ = admin_release_rx.blocking_recv();
                    Ok(())
                })
                .await
        });
        admin_entered_rx.await.unwrap();

        let admin_search_busy_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/admin/items/search?q=Saturated")
                    .header(AUTHORIZATION, format!("Bearer {admin_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            admin_search_busy_resp.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );

        let _ = admin_release_tx.send(());
        held_admin.await.unwrap().unwrap();

        let health_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(health_resp.status(), StatusCode::OK);

        let item_resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/8301")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(item_resp.status(), StatusCode::OK);

        drop(held);

        // 4. Execution timeout also maps cleanly to HTTP 503.
        let timeout_repo = Arc::new(ServerRepo::open_in_memory().unwrap());
        let (lock_entered_tx, lock_entered_rx) = std::sync::mpsc::channel();
        let (lock_release_tx, lock_release_rx) = std::sync::mpsc::channel();
        let repo_for_lock = Arc::clone(&timeout_repo);
        let blocker = std::thread::spawn(move || {
            repo_for_lock
                .with_transaction(|_| {
                    let _ = lock_entered_tx.send(());
                    let _ = lock_release_rx.recv();
                    Ok(())
                })
                .unwrap();
        });
        lock_entered_rx.recv().unwrap();

        let mut timeout_svc =
            CatalogSearchService::new(config_store.clone(), timeout_repo.clone(), upstream.clone());
        timeout_svc.local_search_timeout = Duration::from_millis(30);
        let mut timeout_state = ServerState::with_components(config_store, timeout_repo, upstream);
        timeout_state.search = Arc::new(timeout_svc);
        let timeout_app = build_router(timeout_state);
        let timeout_resp = timeout_app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/search?q=Saturated&source=catalog")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(timeout_resp.status(), StatusCode::SERVICE_UNAVAILABLE);

        let _ = lock_release_tx.send(());
        blocker.join().unwrap();
    }

    #[tokio::test]
    async fn visibility_write_gate_bounds_pending_sqlite_writes_and_fails_closed() {
        use crate::config::CatalogConfig;
        use crate::upstream::MockWorkshopUpstream;
        use crate::{build_router, ServerState};
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::ServiceExt;

        let dir = tempfile::tempdir().unwrap();
        let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
        repo.upsert_item(
            &unit_sample_item(8401, "ShouldNotLeakWhenUnverified"),
            false,
            true,
        )
        .unwrap();

        let config_store = Arc::new(CatalogConfigStore::new(None, CatalogConfig::default()));
        let upstream = Arc::new(MockWorkshopUpstream::new());
        for idx in 0..8u32 {
            let mut unlisted = unit_sample_item(8401, "ShouldNotLeakWhenUnverified");
            unlisted.time_updated = Some(1_700_000_500 + i64::from(idx));
            upstream.insert_search_page(
                SteamSearchRequest {
                    query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
                    file_type: MATCHING_FILE_TYPE_ITEMS,
                    page: 1,
                    num_per_page: 30,
                    search_text: Some(format!("ShouldNotLeak_{idx}")),
                    required_tags: Vec::new(),
                    language: 0,
                    days: None,
                    search_text_target: None,
                },
                WorkshopQueryPage {
                    total: 1,
                    next_cursor: None,
                    outcomes: vec![WorkshopObservation {
                        outcome: WorkshopFetchOutcome::Found { item: unlisted },
                        listed: false,
                        consumer_appid: Some(550),
                    }],
                },
            );
        }

        let mut svc =
            CatalogSearchService::new(config_store.clone(), repo.clone(), upstream.clone());
        svc.visibility_write_queue_wait = Duration::from_millis(40);
        svc.visibility_write_timeout = Duration::from_millis(80);
        let svc = Arc::new(svc);
        let mut state =
            ServerState::with_components(config_store.clone(), repo.clone(), upstream.clone());
        state.search = Arc::clone(&svc);
        let app = build_router(state);

        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let repo_for_writer = Arc::clone(&repo);
        let writer_holder = std::thread::spawn(move || {
            repo_for_writer
                .with_transaction(|_| {
                    let _ = locked_tx.send(());
                    let _ = release_rx.recv();
                    Ok(())
                })
                .unwrap();
        });
        locked_rx.recv().unwrap();

        let mut tasks = Vec::new();
        for idx in 0..8u32 {
            let app_clone = app.clone();
            tasks.push(tokio::spawn(async move {
                app_clone
                    .oneshot(
                        Request::builder()
                            .uri(format!("/api/v1/items/search?q=ShouldNotLeak_{idx}"))
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap()
            }));
        }

        let read_started = Instant::now();
        let health_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(health_resp.status(), StatusCode::OK);
        let item_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/8401")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(item_resp.status(), StatusCode::OK);
        assert!(read_started.elapsed() < Duration::from_secs(2));

        for task in tasks {
            let resp = task.await.unwrap();
            assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        }

        assert!(svc.visibility_write_gate.available_permits() <= MAX_CONCURRENT_VISIBILITY_WRITES);

        let _ = release_tx.send(());
        writer_holder.join().unwrap();

        let wait_recover = Instant::now();
        while svc.visibility_write_gate.available_permits() < MAX_CONCURRENT_VISIBILITY_WRITES {
            assert!(wait_recover.elapsed() < Duration::from_secs(5));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            repo.get_item(WorkshopId(8401)).unwrap().unwrap().is_listed,
            Some(false)
        );

        let after_recover = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/search?q=ShouldNotLeak_0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(after_recover.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn hash_prefixed_id_and_schemeless_steam_url_resolve_untyped_exact_collections() {
        use crate::config::CatalogConfig;
        use crate::upstream::MockWorkshopUpstream;
        use crate::{build_router, ServerState};
        use axum::body::{to_bytes, Body};
        use axum::http::{Request, StatusCode};
        use tower::ServiceExt;

        let dir = tempfile::tempdir().unwrap();
        let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
        let mut short_collection = unit_sample_item(42, "Short ID Coop Collection");
        short_collection.file_type = WorkshopFileType::Collection;
        repo.upsert_item(&short_collection, false, true).unwrap();

        let mut cfg = CatalogConfig::default();
        cfg.search.default_source = SearchSource::Catalog;
        let config_store = Arc::new(CatalogConfigStore::new(None, cfg));
        let upstream = Arc::new(MockWorkshopUpstream::new());
        let state = ServerState::with_components(config_store, repo, upstream);
        let app = build_router(state);

        for uri in [
            "/api/v1/items/search?q=%2342",
            "/api/v1/items/search?q=steamcommunity.com/sharedfiles/filedetails/?id=42",
        ] {
            let resp = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "uri={uri}");
            let body = to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
            let parsed: SearchResponse = serde_json::from_slice(&body).unwrap();
            assert_eq!(parsed.total, 1, "uri={uri}");
            assert_eq!(parsed.items[0].workshop_id, WorkshopId(42));
            assert_eq!(parsed.items[0].file_type, WorkshopFileType::Collection);
        }

        let filtered_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/search?q=%2342&fileType=item")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(filtered_resp.status(), StatusCode::OK);
        let filtered_body = to_bytes(filtered_resp.into_body(), 64 * 1024)
            .await
            .unwrap();
        let filtered_parsed: SearchResponse = serde_json::from_slice(&filtered_body).unwrap();
        assert_eq!(filtered_parsed.total, 0);

        let zero_resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/search?q=%230")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(zero_resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn moka_page_cache_bounds_capacity_expires_stale_and_guards_invalidation() {
        use crate::config::CatalogConfig;
        use crate::upstream::MockWorkshopUpstream;

        let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
        let svc = CatalogSearchService::new(
            Arc::new(CatalogConfigStore::new(None, CatalogConfig::default())),
            repo.clone(),
            Arc::new(MockWorkshopUpstream::new()),
        );
        let gen0 = repo.search_restriction_generation();
        let make_req = |kw: &str| SteamSearchRequest {
            query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            file_type: MATCHING_FILE_TYPE_ITEMS,
            page: 1,
            num_per_page: 30,
            search_text: Some(kw.to_owned()),
            required_tags: Vec::new(),
            language: 0,
            days: None,
            search_text_target: None,
        };
        let make_page = |total, restriction_generation| {
            Arc::new(SharedSteamPage {
                raw: WorkshopQueryPage {
                    total,
                    next_cursor: None,
                    outcomes: Vec::new(),
                },
                restriction_generation,
                restrictions_outcome: OnceCell::new(),
            })
        };
        let make_ctx = |cache_ttl| SteamFetchCtx {
            app_id: 550,
            cache_ttl,
            steam_timeout: Duration::from_secs(4),
            deadline: Instant::now() + Duration::from_secs(4),
            cache_steam_results: true,
            restriction_generation: gen0,
        };

        for idx in 0..(MAX_SEARCH_CACHE_ENTRIES + 64) {
            svc.page_cache.insert(
                make_req(&format!("cap_{idx}")),
                CachedSteamPage {
                    page: make_page(idx, gen0),
                    cached_at: Instant::now(),
                },
            );
        }
        svc.page_cache.run_pending_tasks();
        assert!(svc.page_cache.entry_count() <= MAX_SEARCH_CACHE_ENTRIES);

        let stale_req = make_req("stale");
        svc.page_cache.insert(
            stale_req.clone(),
            CachedSteamPage {
                page: make_page(1, gen0),
                cached_at: Instant::now() - Duration::from_secs(10),
            },
        );
        assert!(svc
            .lookup_cached_page(&stale_req, make_ctx(Duration::ZERO))
            .is_none());
        assert!(svc
            .lookup_cached_page(&stale_req, make_ctx(Duration::from_secs(60)))
            .is_some());
        assert!(svc
            .lookup_cached_page(&stale_req, make_ctx(Duration::from_secs(5)))
            .is_none());
        assert!(!svc.page_cache.contains_key(&stale_req));

        svc.page_cache.insert(
            stale_req.clone(),
            CachedSteamPage {
                page: make_page(2, gen0.wrapping_add(1)),
                cached_at: Instant::now(),
            },
        );
        assert!(svc
            .lookup_cached_page(&stale_req, make_ctx(Duration::from_secs(60)))
            .is_none());
        assert!(!svc.page_cache.contains_key(&stale_req));

        let ptr_req = make_req("ptr_guard");
        let (old_page, new_page) = (make_page(10, gen0), make_page(20, gen0));
        svc.page_cache.insert(
            ptr_req.clone(),
            CachedSteamPage {
                page: Arc::clone(&new_page),
                cached_at: Instant::now(),
            },
        );
        svc.invalidate_cached_page_if_same(&ptr_req, &old_page);
        let kept = svc
            .lookup_cached_page(&ptr_req, make_ctx(Duration::from_secs(60)))
            .unwrap();
        assert!(Arc::ptr_eq(&kept, &new_page));
        svc.invalidate_cached_page_if_same(&ptr_req, &new_page);
        assert!(!svc.page_cache.contains_key(&ptr_req));
    }

    #[tokio::test]
    async fn explicit_steam_is_strict_while_default_steam_falls_back_to_catalog() {
        use crate::config::CatalogConfig;
        use crate::upstream::MockWorkshopUpstream;

        let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
        repo.upsert_item(&unit_sample_item(8501, "Fallback Map"), false, true)
            .unwrap();

        let config_store = Arc::new(CatalogConfigStore::new(None, CatalogConfig::default()));
        let upstream = Arc::new(MockWorkshopUpstream::new());
        upstream.set_fail_searches(true);
        let svc = Arc::new(CatalogSearchService::new(
            config_store.clone(),
            repo.clone(),
            upstream.clone(),
        ));

        // 1. Omitted source (default = steam) falls back to catalog when Steam fails.
        let default_fallback = svc
            .search(
                &SearchQuery {
                    query: Some("Fallback".to_string()),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(default_fallback.mode, SearchExecutionMode::CatalogFallback);
        assert_eq!(default_fallback.response.items.len(), 1);
        assert_eq!(
            default_fallback.response.items[0].workshop_id,
            WorkshopId(8501)
        );

        // 2. Explicit source = steam returns SteamUnavailable instead of falling back.
        let strict_err = svc
            .search(
                &SearchQuery {
                    query: Some("Fallback".to_string()),
                    search_source: Some(SearchSource::Steam),
                    ..Default::default()
                },
                None,
            )
            .await
            .expect_err("explicit steam should fail without fallback");
        assert!(matches!(
            strict_err.downcast_ref::<SearchServiceError>(),
            Some(SearchServiceError::SteamUnavailable(_))
        ));

        // 3. Explicit source = steam rejects catalog-only sorts (title, updated_asc) and non-active status.
        for bad_query in [
            SearchQuery {
                sort: Some("title".to_string()),
                search_source: Some(SearchSource::Steam),
                ..Default::default()
            },
            SearchQuery {
                sort: Some("updated_asc".to_string()),
                search_source: Some(SearchSource::Steam),
                ..Default::default()
            },
            SearchQuery {
                status: Some(WorkshopItemStatus::Removed),
                search_source: Some(SearchSource::Steam),
                ..Default::default()
            },
        ] {
            let err = svc
                .search(&bad_query, None)
                .await
                .expect_err("explicit steam must reject local-only filter/sort");
            assert!(matches!(
                err.downcast_ref::<SearchServiceError>(),
                Some(SearchServiceError::UnsupportedForSource(_))
            ));
        }

        // 4. Omitted source (default = steam) routes title sort cleanly to catalog.
        let title_default = svc
            .search(
                &SearchQuery {
                    sort: Some("title".to_string()),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(title_default.mode, SearchExecutionMode::Catalog);
        assert_eq!(title_default.response.total, 1);

        // 5. Explicit source = catalog rejects Steam-only sorts (trend, toprated).
        for steam_sort in ["trend", "toprated"] {
            let err = svc
                .search(
                    &SearchQuery {
                        sort: Some(steam_sort.to_string()),
                        search_source: Some(SearchSource::Catalog),
                        ..Default::default()
                    },
                    None,
                )
                .await
                .expect_err("catalog must reject steam-only sort");
            assert!(matches!(
                err.downcast_ref::<SearchServiceError>(),
                Some(SearchServiceError::UnsupportedForSource(_))
            ));
        }
    }

    #[tokio::test]
    async fn direct_exact_and_bare_id_enforce_strict_steam_tombstone_ttl_and_sort_rules() {
        let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
        let upstream = Arc::new(crate::upstream::MockWorkshopUpstream::new());
        let config_store = Arc::new(CatalogConfigStore::new(
            None,
            crate::config::CatalogConfig::default(),
        ));
        let svc = Arc::new(CatalogSearchService::new(
            config_store.clone(),
            repo.clone(),
            upstream.clone(),
        ));

        // 1. Tombstoned indexed item: stays suppressed while fresh, recovers from Steam once item_ttl_secs expires.
        let mut tombstoned = unit_sample_item(910001, "Restored Campaign");
        tombstoned.status = WorkshopItemStatus::Removed;
        repo.upsert_item(&tombstoned, false, true).unwrap();
        let mut restored = unit_sample_item(910001, "Restored Campaign Live");
        restored.time_updated = Some(1_800_000_000);
        upstream.insert_item(restored.clone());

        let fresh_res = svc
            .search(
                &SearchQuery {
                    query: Some("#910001".to_string()),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(fresh_res.response.total, 0);
        assert_eq!(upstream.fetch_count(WorkshopId(910001)), 0);

        // Age the tombstone past item_ttl_secs so Steam re-verification runs.
        repo.with_transaction(|tx| {
            tx.execute(
                "UPDATE workshop_items
                 SET last_verified_at = '2020-01-01T00:00:00Z',
                     visibility_verified_at = '2020-01-01T00:00:00Z'
                 WHERE workshop_id = 910001",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        let restored_res = svc
            .search(
                &SearchQuery {
                    query: Some("#910001".to_string()),
                    search_source: Some(SearchSource::Steam),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(restored_res.mode, SearchExecutionMode::Steam);
        assert_eq!(restored_res.response.total, 1);
        assert_eq!(
            restored_res.response.items[0].title,
            "Restored Campaign Live"
        );
        assert_eq!(upstream.fetch_count(WorkshopId(910001)), 1);

        // 2. Explicit source=steam does not silently serve unverified stale local catalog rows.
        let stale_local = unit_sample_item(910002, "Stale Local Title");
        repo.upsert_item(&stale_local, false, true).unwrap();
        let fresh_steam = unit_sample_item(910002, "Fresh Steam Title");
        upstream.insert_item(fresh_steam);

        let strict_live = svc
            .search(
                &SearchQuery {
                    query: Some("#910002".to_string()),
                    sort: Some("title".to_string()),
                    search_source: Some(SearchSource::Steam),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(strict_live.mode, SearchExecutionMode::Steam);
        assert_eq!(strict_live.response.total, 1);
        assert_eq!(strict_live.response.items[0].title, "Fresh Steam Title");
        assert_eq!(upstream.fetch_count(WorkshopId(910002)), 1);

        // Direct #ID still rejects non-active status under explicit source=steam.
        let bad_status = svc
            .search(
                &SearchQuery {
                    query: Some("#910002".to_string()),
                    status: Some(WorkshopItemStatus::Removed),
                    search_source: Some(SearchSource::Steam),
                    ..Default::default()
                },
                None,
            )
            .await
            .expect_err("explicit steam direct query must reject non-active status");
        assert!(matches!(
            bad_status.downcast_ref::<SearchServiceError>(),
            Some(SearchServiceError::UnsupportedForSource(_))
        ));

        // 3. Bare 6+ digit ID under explicit source=steam surfaces SteamUnavailable if GetDetails fails
        //    and QueryFiles does not contain the ID.
        upstream.set_fail_fetches(true);
        let bare_err = svc
            .search(
                &SearchQuery {
                    query: Some("910003".to_string()),
                    search_source: Some(SearchSource::Steam),
                    ..Default::default()
                },
                None,
            )
            .await
            .expect_err("bare 6-digit ID should surface SteamUnavailable on explicit steam");
        assert!(matches!(
            bare_err.downcast_ref::<SearchServiceError>(),
            Some(SearchServiceError::SteamUnavailable(_))
        ));
        upstream.set_fail_fetches(false);

        // 4. sync.enable_read_through = false + explicit source=steam returns SteamUnavailable
        //    instead of serving SQLite labeled as steam.
        config_store
            .update(|cfg| cfg.sync.enable_read_through = false)
            .unwrap();
        let rt_disabled_err = svc
            .search(
                &SearchQuery {
                    query: Some("#910002".to_string()),
                    search_source: Some(SearchSource::Steam),
                    ..Default::default()
                },
                None,
            )
            .await
            .expect_err("disabled read-through must return SteamUnavailable for explicit steam");
        assert!(matches!(
            rt_disabled_err.downcast_ref::<SearchServiceError>(),
            Some(SearchServiceError::SteamUnavailable(_))
        ));
    }
}
