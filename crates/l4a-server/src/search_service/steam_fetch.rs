use super::overlay::search_restrictions_changed;
use super::types::{
    matches_filters, remaining_timeout, ExactLookup, SteamFetchCtx, SteamSearchError,
};
use super::CatalogSearchService;
use crate::config::SyncSection;
use crate::upstream::{SteamSearchRequest, WorkshopObservation, WorkshopQueryPage};
use chrono::Utc;
use l4a_protocol::{
    SearchQuery, WorkshopFetchOutcome, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, Mutex, OnceCell};

pub(super) const MAX_SEARCH_CACHE_ENTRIES: u64 = 512;
const MAX_INFLIGHT_SEARCHES: usize = 64;

pub(super) struct SharedSteamPage {
    pub(super) raw: WorkshopQueryPage,
    pub(super) restriction_generation: u64,
    pub(super) restrictions_outcome: OnceCell<Result<(), SteamSearchError>>,
}

#[derive(Clone)]
pub(super) struct CachedSteamPage {
    pub(super) page: Arc<SharedSteamPage>,
    pub(super) cached_at: Instant,
}

pub(super) type SharedPageResult = Result<Arc<SharedSteamPage>, SteamSearchError>;
pub(super) type SharedExactResult = Result<Option<Arc<WorkshopObservation>>, SteamSearchError>;

pub(super) struct SingleflightMap<K, V> {
    next_id: u64,
    entries: HashMap<K, (u64, broadcast::Receiver<V>)>,
}

impl<K, V> Default for SingleflightMap<K, V> {
    fn default() -> Self {
        Self {
            next_id: 0,
            entries: HashMap::new(),
        }
    }
}

pub(super) enum SingleflightSlot<V> {
    Leader {
        id: u64,
        tx: broadcast::Sender<V>,
        rx: broadcast::Receiver<V>,
    },
    Follower(broadcast::Receiver<V>),
}

impl<K, V> SingleflightMap<K, V>
where
    K: Eq + Hash + Clone,
    V: Clone,
{
    pub(super) fn next_id(&mut self) -> u64 {
        self.next_id = self.next_id.wrapping_add(1);
        self.next_id
    }

    pub(super) fn remove_if_matches(&mut self, key: &K, id: u64) {
        if self
            .entries
            .get(key)
            .is_some_and(|(cur_id, _)| *cur_id == id)
        {
            self.entries.remove(key);
        }
    }

    fn subscribe_or_insert(
        &mut self,
        key: K,
        limit_msg: &str,
    ) -> Result<SingleflightSlot<V>, SteamSearchError> {
        if let Some((_, existing)) = self.entries.get(&key).filter(|(_, rx)| !rx.is_closed()) {
            return Ok(SingleflightSlot::Follower(existing.resubscribe()));
        }
        if self.entries.len() >= MAX_INFLIGHT_SEARCHES {
            return Err(SteamSearchError::Unavailable(limit_msg.to_owned()));
        }
        let (tx, rx) = broadcast::channel(1);
        let id = self.next_id();
        self.entries.insert(key, (id, rx.resubscribe()));
        Ok(SingleflightSlot::Leader { id, tx, rx })
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[cfg(test)]
    pub(super) fn get(&self, key: &K) -> Option<&(u64, broadcast::Receiver<V>)> {
        self.entries.get(key)
    }

    #[cfg(test)]
    pub(super) fn insert(&mut self, key: K, value: (u64, broadcast::Receiver<V>)) {
        self.entries.insert(key, value);
    }
}

pub(super) struct InflightGuard<K, V>
where
    K: Eq + Hash + Clone + Send + 'static,
    V: Clone + Send + 'static,
{
    pub(super) map: Arc<Mutex<SingleflightMap<K, V>>>,
    pub(super) entry: Option<(K, u64)>,
}

impl<K, V> InflightGuard<K, V>
where
    K: Eq + Hash + Clone + Send + 'static,
    V: Clone + Send + 'static,
{
    pub(super) fn new(map: Arc<Mutex<SingleflightMap<K, V>>>, key: K, id: u64) -> Self {
        Self {
            map,
            entry: Some((key, id)),
        }
    }

    pub(super) fn id(&self) -> Option<u64> {
        self.entry.as_ref().map(|(_, id)| *id)
    }

    pub(super) fn disarm(&mut self) {
        self.entry = None;
    }
}

impl<K, V> Drop for InflightGuard<K, V>
where
    K: Eq + Hash + Clone + Send + 'static,
    V: Clone + Send + 'static,
{
    fn drop(&mut self) {
        let Some((key, id)) = self.entry.take() else {
            return;
        };
        if let Ok(mut guard) = self.map.try_lock() {
            guard.remove_if_matches(&key, id);
        } else if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let map = Arc::clone(&self.map);
            handle.spawn(async move {
                map.lock().await.remove_if_matches(&key, id);
            });
        }
    }
}

async fn abort_if_abandoned<K, V>(
    map: &Arc<Mutex<SingleflightMap<K, V>>>,
    key: &K,
    tx: &broadcast::Sender<V>,
    guard: &mut InflightGuard<K, V>,
) -> bool
where
    K: Eq + Hash + Clone + Send + 'static,
    V: Clone + Send + 'static,
{
    if tx.receiver_count() > 1 {
        return false;
    }
    let mut state = map.lock().await;
    if tx.receiver_count() <= 1 {
        if let Some(id) = guard.id() {
            state.remove_if_matches(key, id);
        }
        guard.disarm();
        return true;
    }
    false
}

async fn recv_singleflight<V: Clone>(
    mut rx: broadcast::Receiver<Result<V, SteamSearchError>>,
    wait_budget: Duration,
    timeout_msg: &str,
    closed_prefix: &str,
) -> Result<V, SteamSearchError> {
    tokio::time::timeout(wait_budget, rx.recv())
        .await
        .map_err(|_| SteamSearchError::Unavailable(timeout_msg.to_owned()))?
        .map_err(|err| SteamSearchError::Unavailable(format!("{closed_prefix}: {err}")))?
}

impl CatalogSearchService {
    pub(super) async fn load_exact_match(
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

    pub(super) async fn lookup_exact(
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

        let rx = {
            let mut state = self.inflight_exact.lock().await;
            match state.subscribe_or_insert(wid, "Steam CM 精确检索并发已达上限")? {
                SingleflightSlot::Follower(rx) => rx,
                SingleflightSlot::Leader {
                    id: inflight_id,
                    tx,
                    rx,
                } => {
                    let svc = Arc::clone(self);
                    let inflight_exact = Arc::clone(&self.inflight_exact);
                    tokio::spawn(async move {
                        let mut guard = InflightGuard::new(inflight_exact, wid, inflight_id);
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
                            let mut state = svc.inflight_exact.lock().await;
                            let final_result = final_result.and_then(|observation| {
                                if ctx.restriction_generation
                                    != svc.repo.search_restriction_generation()
                                {
                                    return Err(search_restrictions_changed());
                                }
                                Ok(observation)
                            });
                            state.remove_if_matches(&wid, inflight_id);
                            guard.disarm();
                            let _ = tx.send(final_result);
                        }
                    });
                    rx
                }
            }
        };

        recv_singleflight(
            rx,
            wait_budget,
            "精确 ID Steam CM 检索等待超时",
            "Steam CM 精确检索并发通道异常",
        )
        .await
    }

    async fn execute_exact_rpc(
        &self,
        wid: WorkshopId,
        tx: &broadcast::Sender<SharedExactResult>,
        guard: &mut InflightGuard<WorkshopId, SharedExactResult>,
    ) -> Option<Result<Vec<WorkshopObservation>, SteamSearchError>> {
        self.run_guarded_steam_rpc(&self.inflight_exact, &wid, tx, guard, async move {
            self.upstream.fetch_details(&[wid]).await
        })
        .await
    }

    pub(super) fn lookup_cached_page(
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

    pub(super) fn invalidate_cached_page_if_same(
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

    pub(super) async fn fetch_steam_page_cached(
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

        let rx = {
            let mut state = self.inflight_pages.lock().await;
            if let Some(page) = self.lookup_cached_page(request, ctx) {
                drop(state);
                self.save_page_restrictions(request, &page, ctx.app_id)
                    .await?;
                return Ok(page);
            }

            match state.subscribe_or_insert(request.clone(), "Steam CM 实时搜索并发已达上限")?
            {
                SingleflightSlot::Follower(rx) => rx,
                SingleflightSlot::Leader {
                    id: inflight_id,
                    tx,
                    rx,
                } => {
                    let svc = Arc::clone(self);
                    let inflight_pages = Arc::clone(&self.inflight_pages);
                    let req = request.clone();
                    tokio::spawn(async move {
                        let mut guard =
                            InflightGuard::new(inflight_pages, req.clone(), inflight_id);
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
                            let mut state = svc.inflight_pages.lock().await;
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
                            state.remove_if_matches(&req, inflight_id);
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
            }
        };

        let page = recv_singleflight(
            rx,
            wait_budget,
            "Steam CM 实时搜索等待超时",
            "Steam CM 搜索并发通道异常",
        )
        .await?;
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
        guard: &mut InflightGuard<SteamSearchRequest, SharedPageResult>,
        restriction_generation: u64,
    ) -> Option<SharedPageResult> {
        let res = self
            .run_guarded_steam_rpc(&self.inflight_pages, req, tx, guard, async {
                self.upstream.search_files(req).await
            })
            .await?;
        Some(res.map(|raw| {
            Arc::new(SharedSteamPage {
                raw,
                restriction_generation,
                restrictions_outcome: OnceCell::new(),
            })
        }))
    }

    async fn run_guarded_steam_rpc<K, V, T, Fut>(
        &self,
        map: &Arc<Mutex<SingleflightMap<K, V>>>,
        key: &K,
        tx: &broadcast::Sender<V>,
        guard: &mut InflightGuard<K, V>,
        rpc: Fut,
    ) -> Option<Result<T, SteamSearchError>>
    where
        K: Eq + Hash + Clone + Send + 'static,
        V: Clone + Send + 'static,
        Fut: Future<Output = anyhow::Result<T>>,
    {
        if abort_if_abandoned(map, key, tx, guard).await {
            return None;
        }
        let Ok(permit) = self.steam_rpc_gate.acquire().await else {
            return Some(Err(SteamSearchError::Unavailable(
                "Steam CM 并发闸门已关闭".to_owned(),
            )));
        };
        if abort_if_abandoned(map, key, tx, guard).await {
            return None;
        }
        let res = rpc.await;
        drop(permit);
        Some(res.map_err(|err| SteamSearchError::Unavailable(err.to_string())))
    }
}
