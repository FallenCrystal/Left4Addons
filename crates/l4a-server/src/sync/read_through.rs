use super::{is_stale, with_catalog_source, CatalogSyncCoordinator, PUBLIC_REFRESH_BUDGET};
use crate::db::{CatalogIndexPolicy, StoredItemMeta};
use crate::upstream::{WorkshopObservation, DETAILS_BATCH_SIZE};
use chrono::Utc;
use l4a_protocol::{
    AdminFetchUpstreamResponse, BatchItemsResponse, MetadataSource, WorkshopCollectionRecord,
    WorkshopFetchOutcome, WorkshopFileType, WorkshopId, WorkshopItemRecord,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio::time::Instant;

impl CatalogSyncCoordinator {
    /// 供 `GET /api/v1/items/{id}` 使用：解析单条工坊详情（支持 Read-Through、TTL 过期重刷与 `?refresh=true`）。
    pub async fn resolve_single_item(
        self: &Arc<Self>,
        wid: WorkshopId,
        force_refresh: bool,
    ) -> anyhow::Result<Option<WorkshopItemRecord>> {
        self.resolve_single_until(wid, force_refresh, Instant::now() + PUBLIC_REFRESH_BUDGET)
            .await
    }

    pub(super) async fn resolve_single_until(
        self: &Arc<Self>,
        wid: WorkshopId,
        force_refresh: bool,
        deadline: Instant,
    ) -> anyhow::Result<Option<WorkshopItemRecord>> {
        let sync_cfg = self.config_store.get().sync;
        let cached = self.db_call(move |r| r.get_item(wid)).await?;

        let should_fetch = if cached.as_ref().is_some_and(|m| m.is_admin_override) {
            false
        } else if force_refresh {
            true
        } else if !sync_cfg.enable_read_through {
            false
        } else if let Some(ref meta) = cached {
            is_stale(meta.last_verified_at, sync_cfg.item_ttl_secs)
        } else {
            self.repo
                .negative_status(wid, sync_cfg.item_ttl_secs)
                .is_none()
        };

        if should_fetch {
            let refresh = self.singleflight_refresh(&[wid], deadline).await;
            let current = self.db_call(move |r| r.get_item(wid)).await?;
            if let Err(err) = refresh {
                tracing::warn!(workshop_id = %wid, error = %err, "Steam CM upstream refresh failed");
                if force_refresh && current.is_none() {
                    return Err(err);
                }
            }
            return Ok(current.map(|m| with_catalog_source(m.record)));
        }

        Ok(cached.map(|m| with_catalog_source(m.record)))
    }

    /// 供 `POST /api/v1/items/batch` 使用：批量返回缓存条目，对过期或缺失条目自动合并 Singleflight 上游拉取。
    pub async fn resolve_batch(
        self: &Arc<Self>,
        ids: &[WorkshopId],
        force_refresh: bool,
    ) -> anyhow::Result<BatchItemsResponse> {
        self.resolve_batch_until(ids, force_refresh, Instant::now() + PUBLIC_REFRESH_BUDGET)
            .await
    }

    async fn resolve_batch_until(
        self: &Arc<Self>,
        ids: &[WorkshopId],
        force_refresh: bool,
        deadline: Instant,
    ) -> anyhow::Result<BatchItemsResponse> {
        if ids.is_empty() {
            return Ok(BatchItemsResponse {
                items: Vec::new(),
                missing_ids: Vec::new(),
            });
        }

        let sync_cfg = self.config_store.get().sync;
        let ids_vec = ids.to_vec();
        let (cached_list, _) = self.db_call(move |r| r.get_batch(&ids_vec)).await?;
        let cached_map: HashMap<WorkshopId, StoredItemMeta> = cached_list
            .into_iter()
            .map(|m| (m.record.workshop_id, m))
            .collect();

        let mut to_refresh = Vec::new();
        if force_refresh || sync_cfg.enable_read_through {
            for wid in ids {
                if let Some(meta) = cached_map.get(wid) {
                    if !meta.is_admin_override
                        && (force_refresh
                            || is_stale(meta.last_verified_at, sync_cfg.item_ttl_secs))
                    {
                        to_refresh.push(*wid);
                    }
                } else if force_refresh
                    || self
                        .repo
                        .negative_status(*wid, sync_cfg.item_ttl_secs)
                        .is_none()
                {
                    to_refresh.push(*wid);
                }
            }
        }

        if !to_refresh.is_empty() {
            if let Err(err) = self.singleflight_refresh(&to_refresh, deadline).await {
                tracing::warn!(error = %err, count = to_refresh.len(), "Batch upstream refresh partially failed; falling back to local cache");
            }
        }

        let ids_reload = ids.to_vec();
        let (final_cached, still_missing) = self.db_call(move |r| r.get_batch(&ids_reload)).await?;
        let mut items: Vec<WorkshopItemRecord> = final_cached
            .into_iter()
            .map(|m| with_catalog_source(m.record))
            .collect();

        let mut truly_missing = Vec::new();
        let now = Utc::now();
        for wid in still_missing {
            if let Some(neg_status) = self.repo.negative_status(wid, sync_cfg.item_ttl_secs) {
                items.push(WorkshopItemRecord {
                    workshop_id: wid,
                    file_type: WorkshopFileType::Item,
                    status: neg_status,
                    title: format!("Workshop #{wid}"),
                    description: None,
                    creator_steam_id: None,
                    creator_name: None,
                    preview_url: None,
                    previews: Vec::new(),
                    file_url: None,
                    file_size: None,
                    time_created: None,
                    time_updated: None,
                    tags: Vec::new(),
                    dependencies: Vec::new(),
                    collection_children: Vec::new(),
                    subscriptions: None,
                    favorites: None,
                    source: MetadataSource::CatalogServer,
                    fetched_at: now,
                });
            } else {
                truly_missing.push(wid);
            }
        }

        Ok(BatchItemsResponse {
            items,
            missing_ids: truly_missing,
        })
    }

    /// 供 `GET /api/v1/collections/{id}` 使用：拉取合集并自动补全子条目详情。
    pub async fn resolve_collection(
        self: &Arc<Self>,
        collection_id: WorkshopId,
        force_refresh: bool,
    ) -> anyhow::Result<Option<WorkshopCollectionRecord>> {
        let deadline = Instant::now() + PUBLIC_REFRESH_BUDGET;
        self.resolve_single_until(collection_id, force_refresh, deadline)
            .await?;
        let col_opt = self
            .db_call(move |r| r.get_collection(collection_id))
            .await?;
        let Some(col) = col_opt else {
            return Ok(None);
        };

        if !col.child_ids.is_empty() {
            self.resolve_batch_until(&col.child_ids, force_refresh, deadline)
                .await?;
            return self.db_call(move |r| r.get_collection(collection_id)).await;
        }

        Ok(Some(col))
    }

    /// 管理员手动强制拉取指定 ID（若包含合集则一并拉取合集内全部子条目），并将公开条目纳入目录索引。
    pub async fn admin_force_fetch(
        &self,
        ids: &[WorkshopId],
    ) -> anyhow::Result<AdminFetchUpstreamResponse> {
        self.admin_force_fetch_with_policy(ids, CatalogIndexPolicy::IndexInCatalog)
            .await
    }

    /// 管理员强制重刷已缓存条目，保留原有目录收录状态（避免将仅按 ID 穿透缓存的条目暴露到公开首页）。
    pub async fn admin_refresh_cached(
        &self,
        ids: &[WorkshopId],
    ) -> anyhow::Result<AdminFetchUpstreamResponse> {
        self.admin_force_fetch_with_policy(ids, CatalogIndexPolicy::CacheOnly)
            .await
    }

    async fn admin_force_fetch_with_policy(
        &self,
        ids: &[WorkshopId],
        index_policy: CatalogIndexPolicy,
    ) -> anyhow::Result<AdminFetchUpstreamResponse> {
        let mut seen = HashSet::new();
        let deduped: Vec<WorkshopId> = ids.iter().copied().filter(|id| seen.insert(*id)).collect();
        if deduped.is_empty() {
            return Ok(AdminFetchUpstreamResponse {
                items: Vec::new(),
                removed_ids: Vec::new(),
                unavailable_ids: Vec::new(),
            });
        }

        let outcomes = self.upstream.fetch_details(&deduped).await?;

        let mut child_ids = Vec::new();
        let mut removed_ids = Vec::new();
        let mut unavailable_ids = Vec::new();
        for observation in &outcomes {
            match &observation.outcome {
                WorkshopFetchOutcome::Found { item } => {
                    if item.file_type == WorkshopFileType::Collection {
                        for cid in &item.collection_children {
                            if seen.insert(*cid) {
                                child_ids.push(*cid);
                            }
                        }
                    }
                }
                WorkshopFetchOutcome::Removed { workshop_id, .. } => {
                    removed_ids.push(*workshop_id);
                }
                WorkshopFetchOutcome::PrivateOrUnavailable { workshop_id, .. } => {
                    unavailable_ids.push(*workshop_id);
                }
            }
        }

        self.apply_outcomes(outcomes, index_policy).await?;
        if !child_ids.is_empty() {
            if let Ok(child_outcomes) = self.upstream.fetch_details(&child_ids).await {
                let _ = self.apply_outcomes(child_outcomes, index_policy).await;
            }
        }

        let lookup_ids = deduped;
        let (stored, _) = self.db_call(move |r| r.get_batch(&lookup_ids)).await?;
        let items = stored.into_iter().map(|m| m.record).collect();

        Ok(AdminFetchUpstreamResponse {
            items,
            removed_ids,
            unavailable_ids,
        })
    }

    pub(super) async fn singleflight_refresh(
        self: &Arc<Self>,
        ids: &[WorkshopId],
        deadline: Instant,
    ) -> anyhow::Result<()> {
        let mut receivers = Vec::new();
        let mut leaders = Vec::new();
        {
            let mut map = self.inflight.lock().await;
            for &wid in ids {
                if let Some(rx) = map.get(&wid).filter(|rx| !rx.is_closed()) {
                    receivers.push(rx.resubscribe());
                } else {
                    let (tx, rx) = broadcast::channel(1);
                    receivers.push(rx.resubscribe());
                    map.insert(wid, rx);
                    leaders.push((wid, tx));
                }
            }
        }

        for group in leaders.chunks(DETAILS_BATCH_SIZE) {
            let coordinator = Arc::clone(self);
            let group = group.to_vec();
            // Apply successful chunks independently of other chunks and of the HTTP deadline.
            tokio::spawn(async move {
                let ids: Vec<_> = group.iter().map(|(wid, _)| *wid).collect();
                let result = async {
                    let outcomes = coordinator.upstream.fetch_details(&ids).await?;
                    let verified: HashSet<_> =
                        outcomes.iter().map(|o| o.outcome.workshop_id()).collect();
                    coordinator
                        .apply_outcomes(outcomes, CatalogIndexPolicy::CacheOnly)
                        .await?;
                    Ok::<_, anyhow::Error>(verified)
                }
                .await
                .map_err(|err| err.to_string());

                let mut map = coordinator.inflight.lock().await;
                for (wid, sender) in group {
                    map.remove(&wid);
                    let signal = match &result {
                        Ok(verified) if verified.contains(&wid) => Ok(()),
                        Ok(_) => Err(format!("Steam CM 未核验条目 {wid}")),
                        Err(err) => Err(err.clone()),
                    };
                    let _ = sender.send(signal);
                }
            });
        }
        drop(leaders);

        tokio::time::timeout_at(deadline, async {
            let mut first_error = None;
            for mut rx in receivers {
                if let Err(message) = rx.recv().await? {
                    first_error.get_or_insert_with(|| anyhow::Error::msg(message));
                }
            }
            first_error.map_or(Ok(()), Err)
        })
        .await?
    }

    async fn apply_outcomes(
        &self,
        outcomes: Vec<WorkshopObservation>,
        index_policy: CatalogIndexPolicy,
    ) -> anyhow::Result<u64> {
        let summary = self
            .db_write(move |repo| repo.apply_upstream_outcomes_with_policy(&outcomes, index_policy))
            .await?;
        Ok(summary.active_written())
    }
}
