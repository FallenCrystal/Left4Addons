use super::steam_fetch::SharedSteamPage;
use super::types::{is_public_active_for_app, matches_filters, SteamSearchError, WarmBatch};
use super::CatalogSearchService;
use crate::db::{is_stale_steam_version, CatalogIndexPolicy, QueryAbortedError};
use crate::upstream::{SteamSearchRequest, WorkshopObservation};
use l4a_protocol::{
    SearchQuery, WorkshopFetchOutcome, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use std::sync::Arc;

const WARM_WRITE_CHUNK_SIZE: usize = 25;

impl CatalogSearchService {
    pub(super) async fn apply_local_overlay<'a>(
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

    pub(super) async fn save_page_restrictions(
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

    pub(super) async fn persist_confirmed_restrictions(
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

    pub(super) fn warm_public_results(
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

pub(super) fn search_restrictions_changed() -> SteamSearchError {
    SteamSearchError::Unavailable("Steam CM 搜索期间可见性缓存已失效".to_owned())
}
