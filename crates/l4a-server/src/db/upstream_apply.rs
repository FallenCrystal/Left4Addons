use super::items::dependency_requirements;
use super::{
    is_stale_steam_version, parse_workshop_id_col, serialize_json_enum, workshop_id_to_i64,
    CatalogIndexPolicy, CountsDelta, ItemCountBucket, RestrictionKind, RestrictionMarker,
    ServerRepo, StoredItemMeta, UpstreamApplySummary, MAX_NEGATIVE_CACHE_ENTRIES,
    STATE_BACKFILL_CURSOR, STATE_BACKFILL_SYNCED_TOTAL, STATE_REMOTE_WORKSHOP_TOTAL,
};
use crate::upstream::WorkshopObservation;
use chrono::{DateTime, Utc};
use l4a_protocol::{MetadataSource, WorkshopFetchOutcome, WorkshopId, WorkshopItemStatus};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use std::collections::HashMap;
use std::sync::atomic::Ordering;

/// Feed scans (incremental sync, backfill, search warm) skip touching `last_verified_at` when an
/// item is materially identical and was already verified within this window.
const FEED_NOOP_VERIFY_WINDOW_SECS: i64 = 300;

impl ServerRepo {
    /// 将 SteamKit CM 上游拉取结果原子写入缓存库（默认纳入公开目录索引）。
    pub fn apply_upstream_outcomes(
        &self,
        observations: &[WorkshopObservation],
    ) -> anyhow::Result<UpstreamApplySummary> {
        self.apply_upstream_outcomes_with_policy(observations, CatalogIndexPolicy::IndexInCatalog)
    }

    /// 将 SteamKit CM 上游拉取结果原子写入缓存库：
    /// - 跳过 `is_admin_override = 1` 的管理员锁定条目；
    /// - 按 `index_policy` 区分公开目录同步 (`IndexInCatalog`) 与客户端按 ID 穿透缓存 (`CacheOnly`)；
    /// - 对更新后的组件刷新 `file_url`、依赖与元数据，并在关键字段变化时追加历史修订；
    /// - 对上游变为 `Removed` 或 `PrivateOrUnavailable` 的组件执行墓碑归档（清空失效 `file_url`，私密条目清理公开缓存中的详细信息，已下架条目保留历史元数据）。
    pub fn apply_upstream_outcomes_with_policy(
        &self,
        observations: &[WorkshopObservation],
        index_policy: CatalogIndexPolicy,
    ) -> anyhow::Result<UpstreamApplySummary> {
        if observations.is_empty() {
            return Ok(UpstreamApplySummary::default());
        }
        self.apply_upstream_batch(observations, index_policy, false, None, |_, summary| {
            Ok(summary)
        })
    }

    pub(crate) fn try_skip_unchanged_incremental_page(
        &self,
        observations: &[WorkshopObservation],
    ) -> anyhow::Result<bool> {
        if observations.is_empty() {
            return Ok(true);
        }
        Ok(self
            .try_skip_unchanged_feed_batch(observations, CatalogIndexPolicy::IndexInCatalog, None)?
            .is_some())
    }

    pub(crate) fn apply_incremental_feed_page(
        &self,
        observations: &[WorkshopObservation],
    ) -> anyhow::Result<UpstreamApplySummary> {
        if observations.is_empty() {
            return Ok(UpstreamApplySummary::default());
        }
        if let Some(noop_summary) = self.try_skip_unchanged_feed_batch(
            observations,
            CatalogIndexPolicy::IndexInCatalog,
            None,
        )? {
            return Ok(noop_summary);
        }
        self.apply_upstream_batch(
            observations,
            CatalogIndexPolicy::IndexInCatalog,
            true,
            None,
            |_, summary| Ok(summary),
        )
    }

    pub(crate) fn warm_search_results(
        &self,
        observations: &[WorkshopObservation],
        index_policy: CatalogIndexPolicy,
        restriction_generation: u64,
    ) -> anyhow::Result<()> {
        if observations.is_empty() {
            return Ok(());
        }
        if self
            .try_skip_unchanged_feed_batch(
                observations,
                index_policy,
                Some(restriction_generation),
            )?
            .is_some()
        {
            return Ok(());
        }
        self.apply_upstream_batch(
            observations,
            index_policy,
            true,
            Some(restriction_generation),
            |_, _| Ok(()),
        )
    }

    fn snapshot_negatives_for(
        &self,
        observations: &[WorkshopObservation],
    ) -> HashMap<WorkshopId, RestrictionMarker> {
        let negatives = self.negative_cache.read().unwrap();
        if negatives.is_empty() {
            return HashMap::new();
        }
        let mut out = HashMap::new();
        for obs in observations {
            let wid = obs.outcome.workshop_id();
            if let Some(&marker) = negatives.get(&wid) {
                out.insert(wid, marker);
            }
        }
        out
    }

    /// Pre-checks feed/warm batches on a reader snapshot so 100% unchanged or skipped batches
    /// return without acquiring the writer lock or dirtying WAL pages.
    fn try_skip_unchanged_feed_batch(
        &self,
        observations: &[WorkshopObservation],
        index_policy: CatalogIndexPolicy,
        expected_search_generation: Option<u64>,
    ) -> anyhow::Result<Option<UpstreamApplySummary>> {
        if expected_search_generation
            .is_some_and(|generation| generation != self.search_restriction_generation())
        {
            return Ok(Some(UpstreamApplySummary::default()));
        }
        let promote_catalog = index_policy == CatalogIndexPolicy::IndexInCatalog;
        let negatives = self.snapshot_negatives_for(observations);

        self.with_read_snapshot(|conn| {
            let mut summary = UpstreamApplySummary::default();
            for observation in observations {
                let wid = observation.outcome.workshop_id();
                if negatives.contains_key(&wid) {
                    return Ok(None);
                }
                let observed_at = observation.observed_at();
                let Some(prev) = Self::get_item_with_conn(conn, wid)? else {
                    return Ok(None);
                };
                if index_policy == CatalogIndexPolicy::InsertOnlyCache
                    || (index_policy == CatalogIndexPolicy::RefreshUnindexedCache
                        && prev.catalog_indexed)
                {
                    summary.skipped_stale += 1;
                    continue;
                }
                if prev.is_admin_override {
                    summary.skipped_overrides += 1;
                    continue;
                }
                let incoming_version = match &observation.outcome {
                    WorkshopFetchOutcome::Found { item }
                        if item.status != WorkshopItemStatus::PrivateOrUnavailable =>
                    {
                        item.time_updated
                    }
                    _ => return Ok(None),
                };
                if observed_at <= prev.last_verified_at
                    || is_stale_steam_version(prev.steam_version, incoming_version)
                {
                    let would_promote = promote_catalog
                        && observation.listed
                        && matches!(
                            &observation.outcome,
                            WorkshopFetchOutcome::Found { item }
                                if item.status == WorkshopItemStatus::Active
                        )
                        && !prev.catalog_indexed
                        && prev.record.status == WorkshopItemStatus::Active
                        && (observed_at > prev.visibility_verified_at
                            || prev.is_listed == Some(true));
                    if would_promote {
                        return Ok(None);
                    }
                    summary.skipped_stale += 1;
                    continue;
                }

                let WorkshopFetchOutcome::Found { item } = &observation.outcome else {
                    return Ok(None);
                };
                let visibility_fresh = observed_at <= prev.visibility_verified_at
                    || (prev.is_listed == Some(observation.listed)
                        && (!promote_catalog || !observation.listed || prev.catalog_indexed));
                let verified_recently = (observed_at - prev.last_verified_at).num_seconds()
                    < FEED_NOOP_VERIFY_WINDOW_SECS;
                if visibility_fresh
                    && verified_recently
                    && Self::item_materially_unchanged(&prev, item, observation.consumer_appid)
                {
                    summary.skipped_stale += 1;
                } else {
                    return Ok(None);
                }
            }
            Ok(Some(summary))
        })
    }

    /// Persist restrictions observed during hybrid search without overwriting canonical metadata or inserting unknown unlisted items.
    pub(crate) fn persist_confirmed_restrictions(
        &self,
        observations: &[WorkshopObservation],
    ) -> anyhow::Result<()> {
        if observations.is_empty() {
            return Ok(());
        }
        let mut writer = self.lock_writer()?;
        let negatives = self.snapshot_negatives_for(observations);
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut delta = CountsDelta::default();
        let mut pending_negatives: HashMap<WorkshopId, Option<RestrictionMarker>> = HashMap::new();

        for observation in observations {
            let wid = observation.outcome.workshop_id();
            let observed_at = observation.observed_at();
            let existing = Self::get_item_tx(&tx, wid)?;
            if existing.as_ref().is_some_and(|prev| prev.is_admin_override) {
                continue;
            }
            let incoming_version = match &observation.outcome {
                WorkshopFetchOutcome::Found { item }
                    if item.status != WorkshopItemStatus::PrivateOrUnavailable =>
                {
                    item.time_updated
                }
                _ => None,
            };
            let latest_negative = pending_negatives
                .get(&wid)
                .copied()
                .unwrap_or_else(|| negatives.get(&wid).copied());
            let stale_version = existing
                .as_ref()
                .is_some_and(|prev| is_stale_steam_version(prev.steam_version, incoming_version))
                || latest_negative.is_some_and(|prev| {
                    is_stale_steam_version(prev.steam_version, incoming_version)
                });
            if existing
                .as_ref()
                .is_some_and(|prev| observed_at <= prev.visibility_verified_at)
                || latest_negative.is_some_and(|prev| observed_at <= prev.observed_at)
                || stale_version
            {
                continue;
            }

            match &observation.outcome {
                WorkshopFetchOutcome::Found { item }
                    if item.status == WorkshopItemStatus::Active && !observation.listed =>
                {
                    if let Some(prev) = existing.as_ref() {
                        let wid_i64 = workshop_id_to_i64(wid)?;
                        let before = prev.count_bucket();
                        let after = tx
                            .prepare_cached(
                                "UPDATE workshop_items
                                 SET is_listed = 0,
                                     visibility_verified_at = ?2,
                                     visibility_verified_epoch = NULL,
                                     steam_version = COALESCE(?3, steam_version)
                                 WHERE workshop_id = ?1 AND is_admin_override = 0
                                 RETURNING status, file_type, is_admin_override, catalog_indexed, is_listed",
                            )?
                            .query_row(
                                params![wid_i64, observed_at.to_rfc3339(), item.time_updated],
                                |r| {
                                    Ok(ItemCountBucket::from_columns(
                                        &r.get::<_, String>(0)?,
                                        &r.get::<_, String>(1)?,
                                        r.get(2)?,
                                        r.get(3)?,
                                        r.get(4)?,
                                    ))
                                },
                            )
                            .optional()?;
                        if let Some(after_bucket) = after {
                            delta.record_item_change(Some(before), Some(after_bucket));
                        }
                        pending_negatives.insert(wid, None);
                    } else {
                        pending_negatives.insert(
                            wid,
                            Some(RestrictionMarker {
                                kind: RestrictionKind::UnlistedSearchOnly,
                                observed_at,
                                steam_version: item.time_updated.or_else(|| {
                                    latest_negative.and_then(|prev| prev.steam_version)
                                }),
                            }),
                        );
                    }
                }
                WorkshopFetchOutcome::Found { item }
                    if item.status == WorkshopItemStatus::PrivateOrUnavailable =>
                {
                    Self::apply_restricted_observation_tx(
                        &tx,
                        wid,
                        existing.as_ref(),
                        latest_negative,
                        observed_at,
                        item.status,
                        item.source,
                        "Steam CM 上游标记私密或不可用",
                        &mut pending_negatives,
                        &mut delta,
                    )?;
                }
                WorkshopFetchOutcome::Removed { source, reason, .. } => {
                    Self::apply_restricted_observation_tx(
                        &tx,
                        wid,
                        existing.as_ref(),
                        latest_negative,
                        observed_at,
                        WorkshopItemStatus::Removed,
                        *source,
                        reason.as_deref().unwrap_or("Steam CM 上游标记已下架"),
                        &mut pending_negatives,
                        &mut delta,
                    )?;
                }
                WorkshopFetchOutcome::PrivateOrUnavailable { source, reason, .. } => {
                    Self::apply_restricted_observation_tx(
                        &tx,
                        wid,
                        existing.as_ref(),
                        latest_negative,
                        observed_at,
                        WorkshopItemStatus::PrivateOrUnavailable,
                        *source,
                        reason.as_deref().unwrap_or("Steam CM 上游标记私密或不可用"),
                        &mut pending_negatives,
                        &mut delta,
                    )?;
                }
                WorkshopFetchOutcome::Found { .. } => {}
            }
        }

        tx.commit()?;
        self.apply_counts_delta(delta);
        self.apply_pending_negatives(pending_negatives);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_restricted_observation_tx(
        tx: &Transaction<'_>,
        wid: WorkshopId,
        existing: Option<&StoredItemMeta>,
        latest_negative: Option<RestrictionMarker>,
        observed_at: DateTime<Utc>,
        status: WorkshopItemStatus,
        source: MetadataSource,
        reason: &str,
        pending_negatives: &mut HashMap<WorkshopId, Option<RestrictionMarker>>,
        delta: &mut CountsDelta,
    ) -> anyhow::Result<bool> {
        if let Some(prev) = existing {
            Self::apply_tombstone_tx(tx, prev, observed_at, status, source, reason, delta)?;
            pending_negatives.insert(wid, None);
            Ok(true)
        } else {
            if let (WorkshopItemStatus::PrivateOrUnavailable, Ok(wid_i64)) =
                (status, i64::try_from(wid.as_u64()))
            {
                tx.prepare_cached(
                    "UPDATE workshop_item_dependencies SET dep_title = NULL
                     WHERE dep_workshop_id = ?1 AND dep_title IS NOT NULL",
                )?
                .execute(params![wid_i64])?;
            }
            let kind = match status {
                WorkshopItemStatus::Removed => RestrictionKind::Removed,
                _ => RestrictionKind::PrivateOrUnavailable,
            };
            pending_negatives.insert(
                wid,
                Some(RestrictionMarker {
                    kind,
                    observed_at,
                    steam_version: latest_negative.and_then(|prev| prev.steam_version),
                }),
            );
            Ok(false)
        }
    }

    fn apply_pending_negatives(
        &self,
        pending_negatives: HashMap<WorkshopId, Option<RestrictionMarker>>,
    ) {
        if pending_negatives.is_empty() {
            return;
        }
        let mut negatives = self.negative_cache.write().unwrap();
        for (wid, update) in pending_negatives {
            if let Some(observation) = update {
                if !negatives.contains_key(&wid) && negatives.len() >= MAX_NEGATIVE_CACHE_ENTRIES {
                    // Cached results may still rely on the markers we are about to forget.
                    self.search_restriction_generation
                        .fetch_add(1, Ordering::AcqRel);
                    let remove_count = (MAX_NEGATIVE_CACHE_ENTRIES / 4).max(1);
                    let mut by_age: Vec<(WorkshopId, DateTime<Utc>)> = negatives
                        .iter()
                        .map(|(&id, obs)| (id, obs.observed_at))
                        .collect();
                    by_age.sort_by_key(|&(_, at)| at);
                    for (evict_id, _) in by_age.into_iter().take(remove_count) {
                        negatives.remove(&evict_id);
                    }
                }
                negatives.insert(wid, observation);
            } else {
                negatives.remove(&wid);
            }
        }
    }

    pub(crate) fn apply_backfill_page(
        &self,
        observations: &[WorkshopObservation],
        next_cursor: &str,
        remote_total: u64,
    ) -> anyhow::Result<u64> {
        // Checkpoint the page with its writes so a retry can still count membership-only updates.
        self.apply_upstream_batch(
            observations,
            CatalogIndexPolicy::IndexInCatalog,
            false,
            None,
            |tx, summary| {
                let count = summary.active_written();
                let prev_total = Self::get_sync_state_with_conn(tx, STATE_BACKFILL_SYNCED_TOTAL)?
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(0);
                Self::set_sync_states_tx(
                    tx,
                    &[
                        (STATE_BACKFILL_CURSOR, next_cursor),
                        (
                            STATE_BACKFILL_SYNCED_TOTAL,
                            &prev_total.saturating_add(count).to_string(),
                        ),
                    ],
                )?;
                if remote_total > 0 {
                    Self::set_sync_states_tx(
                        tx,
                        &[(STATE_REMOTE_WORKSHOP_TOTAL, &remote_total.to_string())],
                    )?;
                }
                Ok(count)
            },
        )
    }

    fn apply_upstream_batch<T>(
        &self,
        observations: &[WorkshopObservation],
        index_policy: CatalogIndexPolicy,
        allow_noop_skip: bool,
        expected_search_generation: Option<u64>,
        finish: impl FnOnce(&Transaction<'_>, UpstreamApplySummary) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let promote_catalog = index_policy == CatalogIndexPolicy::IndexInCatalog;
        // Negative observations for unknown IDs must take part in the same write ordering.
        let mut writer = self.lock_writer()?;
        let observations = if expected_search_generation
            .is_some_and(|generation| generation != self.search_restriction_generation())
        {
            &[]
        } else {
            observations
        };
        let negatives = self.snapshot_negatives_for(observations);
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut delta = CountsDelta::default();
        let mut pending_negatives: HashMap<WorkshopId, Option<RestrictionMarker>> = HashMap::new();
        let mut summary = UpstreamApplySummary::default();

        for observation in observations {
            let wid = observation.outcome.workshop_id();
            let observed_at = observation.observed_at();
            let existing = Self::get_item_tx(&tx, wid)?;
            if existing.as_ref().is_some_and(|prev| {
                index_policy == CatalogIndexPolicy::InsertOnlyCache
                    || (index_policy == CatalogIndexPolicy::RefreshUnindexedCache
                        && prev.catalog_indexed)
            }) {
                summary.skipped_stale += 1;
                continue;
            }
            if existing.as_ref().is_some_and(|prev| prev.is_admin_override) {
                summary.skipped_overrides += 1;
                continue;
            }
            let incoming_version = match &observation.outcome {
                WorkshopFetchOutcome::Found { item }
                    if item.status != WorkshopItemStatus::PrivateOrUnavailable =>
                {
                    item.time_updated
                }
                _ => None,
            };
            let latest_negative = pending_negatives
                .get(&wid)
                .copied()
                .unwrap_or_else(|| negatives.get(&wid).copied());
            let stale_version = existing
                .as_ref()
                .is_some_and(|prev| is_stale_steam_version(prev.steam_version, incoming_version))
                || latest_negative.is_some_and(|prev| {
                    is_stale_steam_version(prev.steam_version, incoming_version)
                });
            let stale_hard_negative = latest_negative.is_some_and(|prev| {
                prev.kind != RestrictionKind::UnlistedSearchOnly && observed_at <= prev.observed_at
            });
            if existing
                .as_ref()
                .is_some_and(|prev| observed_at <= prev.last_verified_at)
                || stale_hard_negative
                || stale_version
            {
                let can_promote_existing = promote_catalog
                    && observation.listed
                    && matches!(
                        &observation.outcome,
                        WorkshopFetchOutcome::Found { item }
                            if item.status == WorkshopItemStatus::Active
                    )
                    && existing.as_ref().is_some_and(|prev| {
                        !prev.catalog_indexed
                            && prev.record.status == WorkshopItemStatus::Active
                            && (observed_at > prev.visibility_verified_at
                                || prev.is_listed == Some(true))
                    });
                let promoted = if can_promote_existing {
                    let prev = existing.as_ref().expect("checked above");
                    let before = prev.count_bucket();
                    let after = tx
                        .prepare_cached(
                            "UPDATE workshop_items
                             SET catalog_indexed = 1,
                                 visibility_verified_epoch = CASE
                                     WHEN status = 'active' AND is_admin_override = 0
                                     THEN COALESCE(visibility_verified_epoch, unixepoch(COALESCE(visibility_verified_at, last_verified_at)), 0)
                                     ELSE NULL
                                 END
                             WHERE workshop_id = ?1 AND catalog_indexed = 0 AND is_listed = 1
                             RETURNING status, file_type, is_admin_override, catalog_indexed, is_listed",
                        )?
                        .query_row(params![workshop_id_to_i64(wid)?], |r| {
                            Ok(ItemCountBucket::from_columns(
                                &r.get::<_, String>(0)?,
                                &r.get::<_, String>(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                            ))
                        })
                        .optional()?;
                    if let Some(after_bucket) = after {
                        delta.record_item_change(Some(before), Some(after_bucket));
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if promoted {
                    summary.catalog_promoted += 1;
                } else {
                    summary.skipped_stale += 1;
                }
                continue;
            }

            let stale_unlisted_marker = existing.is_none()
                && latest_negative.is_some_and(|prev| {
                    prev.kind == RestrictionKind::UnlistedSearchOnly
                        && observed_at <= prev.observed_at
                });
            if stale_unlisted_marker {
                let allow_unlisted_detail_cache = !observation.listed
                    && matches!(
                        &observation.outcome,
                        WorkshopFetchOutcome::Found { item }
                            if item.status == WorkshopItemStatus::Active
                    );
                if !allow_unlisted_detail_cache {
                    summary.skipped_stale += 1;
                    continue;
                }
            }

            let visibility_stale_on_existing = existing
                .as_ref()
                .is_some_and(|prev| observed_at <= prev.visibility_verified_at);

            let (status, source, reason) = match &observation.outcome {
                WorkshopFetchOutcome::Found { item }
                    if item.status != WorkshopItemStatus::PrivateOrUnavailable =>
                {
                    if i64::try_from(wid.as_u64()).is_err() {
                        continue;
                    }
                    let changed = existing.as_ref().is_none_or(|prev| {
                        prev.record.status != item.status
                            || prev.record.title != item.title
                            || prev.record.time_updated != item.time_updated
                            || prev.record.file_url != item.file_url
                            || dependency_requirements(&prev.record.dependencies)
                                != dependency_requirements(&item.dependencies)
                    });
                    let (next_listed, next_vis_at, next_steam_ver, next_indexed) =
                        if visibility_stale_on_existing {
                            (None, None, item.time_updated, None)
                        } else if stale_unlisted_marker {
                            let marker = latest_negative.expect("checked above");
                            (
                                Some(false),
                                Some(marker.observed_at),
                                marker.steam_version.or(item.time_updated),
                                None,
                            )
                        } else {
                            (
                                Some(observation.listed),
                                Some(observed_at),
                                item.time_updated,
                                (promote_catalog && observation.listed).then_some(true),
                            )
                        };

                    let mut handled_without_full_upsert = false;
                    if !changed {
                        if let Some(prev) = existing.as_ref() {
                            if Self::item_materially_unchanged(
                                prev,
                                item,
                                observation.consumer_appid,
                            ) {
                                let membership_unchanged = (next_listed.is_none()
                                    || next_listed == prev.is_listed)
                                    && (next_indexed != Some(true) || prev.catalog_indexed);
                                let verified_recently = (observed_at - prev.last_verified_at)
                                    .num_seconds()
                                    < FEED_NOOP_VERIFY_WINDOW_SECS;
                                if allow_noop_skip && membership_unchanged && verified_recently {
                                    if latest_negative.is_some()
                                        || pending_negatives.contains_key(&wid)
                                    {
                                        pending_negatives.insert(wid, None);
                                    }
                                    summary.skipped_stale += 1;
                                    continue;
                                }
                                Self::touch_unchanged_item_tx(
                                    &tx,
                                    prev,
                                    item.fetched_at,
                                    next_listed,
                                    next_vis_at,
                                    next_steam_ver,
                                    next_indexed,
                                    observation.consumer_appid,
                                    &mut delta,
                                )?;
                                handled_without_full_upsert = true;
                            }
                        }
                    }

                    if !handled_without_full_upsert {
                        Self::upsert_item_tx(
                            &tx,
                            item,
                            false,
                            true,
                            changed,
                            next_listed,
                            next_vis_at,
                            next_steam_ver,
                            next_indexed,
                            observation.consumer_appid,
                            &mut delta,
                        )?;
                    }
                    if latest_negative.is_some() || pending_negatives.contains_key(&wid) {
                        pending_negatives.insert(wid, None);
                    }
                    summary.active_upserted += 1;
                    continue;
                }
                WorkshopFetchOutcome::Found { item } => {
                    (item.status, item.source, "Steam CM 上游标记私密或不可用")
                }
                WorkshopFetchOutcome::Removed { source, reason, .. } => (
                    WorkshopItemStatus::Removed,
                    *source,
                    reason.as_deref().unwrap_or("Steam CM 上游标记已下架"),
                ),
                WorkshopFetchOutcome::PrivateOrUnavailable { source, reason, .. } => (
                    WorkshopItemStatus::PrivateOrUnavailable,
                    *source,
                    reason.as_deref().unwrap_or("Steam CM 上游标记私密或不可用"),
                ),
            };
            if visibility_stale_on_existing {
                summary.skipped_stale += 1;
                continue;
            }
            if Self::apply_restricted_observation_tx(
                &tx,
                wid,
                existing.as_ref(),
                latest_negative,
                observed_at,
                status,
                source,
                reason,
                &mut pending_negatives,
                &mut delta,
            )? {
                summary.tombstoned += 1;
            }
        }

        let result = finish(&tx, summary)?;
        tx.commit()?;
        self.apply_counts_delta(delta);
        self.apply_pending_negatives(pending_negatives);
        Ok(result)
    }

    pub(crate) fn negative_status(
        &self,
        wid: WorkshopId,
        ttl_secs: u64,
    ) -> Option<WorkshopItemStatus> {
        let entries = self.negative_cache.read().unwrap();
        let entry = entries.get(&wid)?;
        let status = match entry.kind {
            RestrictionKind::Removed => WorkshopItemStatus::Removed,
            RestrictionKind::PrivateOrUnavailable => WorkshopItemStatus::PrivateOrUnavailable,
            RestrictionKind::UnlistedSearchOnly => return None,
        };
        let age = (Utc::now() - entry.observed_at).num_seconds().max(0) as u64;
        (age < ttl_secs).then_some(status)
    }

    pub(crate) fn search_restrictions(
        &self,
        ids: &[WorkshopId],
    ) -> HashMap<WorkshopId, RestrictionMarker> {
        let entries = self.negative_cache.read().unwrap();
        ids.iter()
            .filter_map(|id| entries.get(id).map(|marker| (*id, *marker)))
            .collect()
    }

    pub(crate) fn search_restriction_generation(&self) -> u64 {
        self.search_restriction_generation.load(Ordering::Acquire)
    }

    pub(crate) fn has_fresh_search_restriction(&self, wid: WorkshopId, ttl_secs: u64) -> bool {
        let entries = self.negative_cache.read().unwrap();
        let Some(entry) = entries.get(&wid) else {
            return false;
        };
        let age = (Utc::now() - entry.observed_at).num_seconds().max(0) as u64;
        age < ttl_secs
    }

    /// Queries the partial covering index `idx_workshop_items_listing_recheck_v1` directly
    /// without scanning the `workshop_items` table B-tree.
    pub(crate) fn listing_recheck_ids(
        &self,
        after: Option<(i64, WorkshopId)>,
        verified_before: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<(i64, WorkshopId)>> {
        let conn = self.lock_reader()?;
        let mut stmt = conn.prepare_cached(
            "SELECT visibility_verified_epoch, workshop_id
             FROM workshop_items
             WHERE visibility_verified_epoch IS NOT NULL
               AND visibility_verified_epoch <= ?1
               AND (visibility_verified_epoch, workshop_id) > (?2, ?3)
             ORDER BY visibility_verified_epoch ASC, workshop_id ASC
             LIMIT ?4",
        )?;
        let (after_epoch, after_id) = match after {
            Some((epoch, wid)) => (epoch, workshop_id_to_i64(wid)?),
            None => (i64::MIN, 0),
        };
        let rows = stmt.query_map(
            params![verified_before, after_epoch, after_id, limit as i64],
            |row| {
                let epoch: i64 = row.get(0)?;
                let wid = parse_workshop_id_col(1, row.get(1)?)?;
                Ok((epoch, wid))
            },
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    fn apply_tombstone_tx(
        tx: &Connection,
        prev: &StoredItemMeta,
        observed_at: DateTime<Utc>,
        next_status: WorkshopItemStatus,
        source: MetadataSource,
        reason: &str,
        delta: &mut CountsDelta,
    ) -> anyhow::Result<()> {
        let wid = prev.record.workshop_id;
        let wid_i64 = workshop_id_to_i64(wid)?;
        let observed_at = observed_at.to_rfc3339();
        let before = prev.count_bucket();
        let after = tx
            .prepare_cached(
                "UPDATE workshop_items
                 SET status = ?2, file_url = NULL, source = ?3,
                     fetched_at = ?4, removed_at = COALESCE(removed_at, ?4),
                     last_verified_at = ?4, visibility_verified_at = ?4,
                     visibility_verified_epoch = NULL
                 WHERE workshop_id = ?1
                 RETURNING status, file_type, is_admin_override, catalog_indexed, is_listed",
            )?
            .query_row(
                params![
                    wid_i64,
                    serialize_json_enum(&next_status),
                    serialize_json_enum(&source),
                    observed_at,
                ],
                |r| {
                    Ok(ItemCountBucket::from_columns(
                        &r.get::<_, String>(0)?,
                        &r.get::<_, String>(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                    ))
                },
            )?;
        delta.record_item_change(Some(before), Some(after));

        if next_status == WorkshopItemStatus::PrivateOrUnavailable {
            Self::scrub_private_details_tx(tx, Some(wid), true)?;
        }
        if prev.record.status != next_status {
            let rev_record = Self::get_item_tx(tx, wid)?
                .ok_or_else(|| anyhow::anyhow!("更新墓碑后找不到工坊条目 {wid}"))?
                .record;
            Self::insert_revision_tx(tx, &rev_record, &Utc::now().to_rfc3339(), delta)?;
            Self::append_audit_log_tx(
                tx,
                Some(wid),
                "steamkit-sync",
                "tombstone_detected",
                reason,
                Some(next_status),
                prev.record.time_updated,
                delta,
            )?;
        }
        Ok(())
    }

    pub(super) fn scrub_private_details_tx(
        tx: &Connection,
        wid: Option<WorkshopId>,
        update_index: bool,
    ) -> anyhow::Result<()> {
        if let Some(wid) = wid {
            // Fast O(log N) primary-key / child-index path for single-item private tombstones.
            let wid_i64 = workshop_id_to_i64(wid)?;
            tx.prepare_cached(
                "UPDATE workshop_item_dependencies
                 SET dep_title = NULL
                 WHERE dep_workshop_id = ?1 AND dep_title IS NOT NULL",
            )?
            .execute(params![wid_i64])?;

            tx.prepare_cached(
                "DELETE FROM workshop_item_dependencies
                 WHERE parent_workshop_id = ?1
                   AND EXISTS (
                       SELECT 1 FROM workshop_items
                       WHERE workshop_id = ?1
                         AND status = 'private_or_unavailable'
                         AND is_admin_override = 0
                   )",
            )?
            .execute(params![wid_i64])?;

            let needs_fts_scrub = if update_index {
                tx.prepare_cached(
                    "SELECT 1 FROM workshop_items
                     WHERE workshop_id = ?1
                       AND status = 'private_or_unavailable'
                       AND is_admin_override = 0
                       AND (title IS NOT 'Workshop #' || workshop_id
                            OR description IS NOT NULL OR creator_name IS NOT NULL)",
                )?
                .exists(params![wid_i64])?
            } else {
                false
            };

            tx.prepare_cached(
                "UPDATE workshop_items
                 SET title = 'Workshop #' || workshop_id, description = NULL,
                     creator_steam_id = NULL, creator_name = NULL, preview_url = NULL,
                     previews_json = '[]', file_url = NULL, file_size = NULL,
                     time_created = NULL, time_updated = NULL, tags_json = '[]',
                     collection_children_json = '[]', subscriptions = NULL, favorites = NULL,
                     visibility_verified_epoch = NULL
                 WHERE workshop_id = ?1
                   AND status = 'private_or_unavailable'
                   AND is_admin_override = 0",
            )?
            .execute(params![wid_i64])?;

            if needs_fts_scrub {
                Self::upsert_search_index_tx(
                    tx,
                    wid_i64,
                    &format!("Workshop #{wid_i64}"),
                    None,
                    None,
                )?;
            }
            return Ok(());
        }

        // One-time migration sweep for legacy databases.
        tx.execute(
            "UPDATE workshop_item_dependencies SET dep_title = NULL
             WHERE dep_title IS NOT NULL AND dep_workshop_id IN (
                 SELECT workshop_id FROM workshop_items
                 WHERE status = 'private_or_unavailable'
             )",
            [],
        )?;
        tx.execute(
            "DELETE FROM workshop_item_dependencies WHERE parent_workshop_id IN (
                SELECT workshop_id FROM workshop_items
                WHERE status = 'private_or_unavailable' AND is_admin_override = 0
            )",
            [],
        )?;
        let mut changed_ids = Vec::new();
        if update_index {
            let mut stmt = tx.prepare(
                "SELECT workshop_id FROM workshop_items
                 WHERE status = 'private_or_unavailable' AND is_admin_override = 0
                   AND (title IS NOT 'Workshop #' || workshop_id
                        OR description IS NOT NULL OR creator_name IS NOT NULL)",
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
            changed_ids = rows.collect::<Result<Vec<_>, _>>()?;
        }
        tx.execute(
            "UPDATE workshop_items
             SET title = 'Workshop #' || workshop_id, description = NULL,
                 creator_steam_id = NULL, creator_name = NULL, preview_url = NULL,
                 previews_json = '[]', file_url = NULL, file_size = NULL,
                 time_created = NULL, time_updated = NULL, tags_json = '[]',
                 collection_children_json = '[]', subscriptions = NULL, favorites = NULL,
                 visibility_verified_epoch = NULL
             WHERE status = 'private_or_unavailable' AND is_admin_override = 0
               AND (title IS NOT 'Workshop #' || workshop_id
                    OR description IS NOT NULL OR creator_name IS NOT NULL
                    OR preview_url IS NOT NULL OR file_url IS NOT NULL
                    OR previews_json != '[]' OR tags_json != '[]'
                    OR collection_children_json != '[]')",
            [],
        )?;
        for scrub_wid in changed_ids {
            Self::upsert_search_index_tx(
                tx,
                scrub_wid,
                &format!("Workshop #{scrub_wid}"),
                None,
                None,
            )?;
        }
        Ok(())
    }
}
