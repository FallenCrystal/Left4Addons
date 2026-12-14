use super::overlay::search_restrictions_changed;
use super::types::{
    matches_filters, remaining_timeout, ExactLookup, SteamFetchCtx, SteamSearchError,
};
use super::CatalogSearchService;
use crate::config::SyncSection;
use crate::singleflight::{recv_timeout, AcquireResult, SingleflightLeader};
use crate::upstream::{SteamSearchRequest, WorkshopObservation, WorkshopQueryPage};
use chrono::Utc;
use l4a_protocol::{
    SearchQuery, WorkshopFetchOutcome, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use std::future::Future;
use std::hash::Hash;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::OnceCell;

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
        let wait_budget = remaining_budget(ctx.deadline)?;

        let rx = match self
            .inflight_exact
            .acquire(wid, Some(MAX_INFLIGHT_SEARCHES))
            .await
        {
            AcquireResult::Full => {
                return Err(SteamSearchError::Unavailable(
                    "Steam CM 精确检索并发已达上限".to_owned(),
                ));
            }
            AcquireResult::Follower(rx) => rx,
            AcquireResult::Leader { mut leader, rx } => {
                let svc = Arc::clone(self);
                tokio::spawn(async move {
                    let Some(fetch_result) = svc
                        .run_timed_steam_rpc(
                            &mut leader,
                            ctx.steam_timeout,
                            "精确 ID Steam CM 检索超时",
                            async { svc.upstream.fetch_details(&[wid]).await },
                        )
                        .await
                    else {
                        return;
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

                    let _ = leader
                        .finish_with(|| {
                            final_result.and_then(|observation| {
                                if ctx.restriction_generation
                                    != svc.repo.search_restriction_generation()
                                {
                                    return Err(search_restrictions_changed());
                                }
                                Ok(observation)
                            })
                        })
                        .await;
                });
                rx
            }
            AcquireResult::Cached(()) => unreachable!(),
        };

        recv_timeout(
            rx,
            wait_budget,
            || SteamSearchError::Unavailable("精确 ID Steam CM 检索等待超时".to_owned()),
            |err| SteamSearchError::Unavailable(format!("Steam CM 精确检索并发通道异常: {err}")),
        )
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
        let wait_budget = remaining_budget(ctx.deadline)?;

        if let Some(page) = self.lookup_cached_page(request, ctx) {
            self.save_page_restrictions(request, &page, ctx.app_id)
                .await?;
            return Ok(page);
        }

        let rx = match self
            .inflight_pages
            .acquire_or_cached(request.clone(), Some(MAX_INFLIGHT_SEARCHES), || {
                self.lookup_cached_page(request, ctx)
            })
            .await
        {
            AcquireResult::Cached(page) => {
                self.save_page_restrictions(request, &page, ctx.app_id)
                    .await?;
                return Ok(page);
            }
            AcquireResult::Full => {
                return Err(SteamSearchError::Unavailable(
                    "Steam CM 实时搜索并发已达上限".to_owned(),
                ));
            }
            AcquireResult::Follower(rx) => rx,
            AcquireResult::Leader { mut leader, rx } => {
                let svc = Arc::clone(self);
                let req = request.clone();
                tokio::spawn(async move {
                    let Some(raw_res) = svc
                        .run_timed_steam_rpc(
                            &mut leader,
                            ctx.steam_timeout,
                            "Steam CM 实时搜索超时",
                            async { svc.upstream.search_files(&req).await },
                        )
                        .await
                    else {
                        return;
                    };

                    let result: SharedPageResult = raw_res.map(|raw| {
                        Arc::new(SharedSteamPage {
                            raw,
                            restriction_generation: ctx.restriction_generation,
                            restrictions_outcome: OnceCell::new(),
                        })
                    });

                    let result = leader
                        .finish_with(|| {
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
                            result
                        })
                        .await;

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

        let page = recv_timeout(
            rx,
            wait_budget,
            || SteamSearchError::Unavailable("Steam CM 实时搜索等待超时".to_owned()),
            |err| SteamSearchError::Unavailable(format!("Steam CM 搜索并发通道异常: {err}")),
        )
        .await?;
        self.save_page_restrictions(request, &page, ctx.app_id)
            .await?;
        if page.restriction_generation != ctx.restriction_generation {
            return Err(search_restrictions_changed());
        }
        Ok(page)
    }

    async fn run_timed_steam_rpc<K, V, T, Fut>(
        &self,
        leader: &mut SingleflightLeader<K, V>,
        timeout: Duration,
        timeout_msg: &str,
        rpc: Fut,
    ) -> Option<Result<T, SteamSearchError>>
    where
        K: Eq + Hash + Clone + Send + 'static,
        V: Clone + Send + 'static,
        Fut: Future<Output = anyhow::Result<T>>,
    {
        match tokio::time::timeout(timeout, async {
            if leader.is_abandoned().await {
                return None;
            }
            let Ok(permit) = self.steam_rpc_gate.acquire().await else {
                return Some(Err(SteamSearchError::Unavailable(
                    "Steam CM 并发闸门已关闭".to_owned(),
                )));
            };
            if leader.is_abandoned().await {
                return None;
            }
            let res = rpc.await;
            drop(permit);
            Some(res.map_err(|err| SteamSearchError::Unavailable(err.to_string())))
        })
        .await
        {
            Ok(outcome) => outcome,
            Err(_) => Some(Err(SteamSearchError::Unavailable(timeout_msg.to_owned()))),
        }
    }
}

fn remaining_budget(deadline: Instant) -> Result<Duration, SteamSearchError> {
    remaining_timeout(deadline).map_err(|err| SteamSearchError::Unavailable(err.to_string()))
}
