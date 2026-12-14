mod restrictions;
mod tombstone;

use super::codec::{workshop_id_to_i64, RowExt};
use super::counts::{CountsDelta, ItemCountBucket};
use super::items::dependency_requirements;
use super::{
    is_stale_steam_version, CatalogIndexPolicy, RestrictionKind, RestrictionMarker, ServerRepo,
    UpstreamApplySummary, STATE_BACKFILL_CURSOR, STATE_BACKFILL_SYNCED_TOTAL,
    STATE_REMOTE_WORKSHOP_TOTAL,
};
use crate::upstream::WorkshopObservation;
use chrono::DateTime;
use l4a_protocol::{WorkshopFetchOutcome, WorkshopId, WorkshopItemStatus};
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};
use std::collections::HashMap;
use std::sync::Arc;

impl ServerRepo {
    fn with_upstream_write_tx<T>(
        &self,
        f: impl FnOnce(
            &Transaction<'_>,
            &mut CountsDelta,
            &mut HashMap<WorkshopId, Option<RestrictionMarker>>,
        ) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let mut writer = self.lock_writer()?;
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut delta = CountsDelta::default();
        let mut pending_negatives = HashMap::new();
        let result = f(&tx, &mut delta, &mut pending_negatives)?;
        tx.commit()?;
        self.apply_counts_delta(delta);
        self.apply_pending_negatives(pending_negatives);
        Ok(result)
    }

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
        self.apply_upstream_batch(observations, index_policy, None, |_, summary| Ok(summary))
    }

    pub(crate) fn can_skip_incremental_page(
        &self,
        observations: &[WorkshopObservation],
    ) -> anyhow::Result<bool> {
        self.can_skip_feed_batch(observations, CatalogIndexPolicy::IndexInCatalog, None)
    }

    pub(crate) async fn warm_search_results(
        self: &Arc<Self>,
        observations: Vec<WorkshopObservation>,
        index_policy: CatalogIndexPolicy,
        restriction_generation: u64,
    ) -> anyhow::Result<()> {
        if observations.is_empty() {
            return Ok(());
        }
        let (observations, skip) = self
            .read_async(move |repo| {
                let skip = repo.can_skip_feed_batch(
                    &observations,
                    index_policy,
                    Some(restriction_generation),
                )?;
                Ok((observations, skip))
            })
            .await?;
        if skip {
            return Ok(());
        }
        self.write_async(move |repo| {
            repo.apply_upstream_batch(
                &observations,
                index_policy,
                Some(restriction_generation),
                |_, _| Ok(()),
            )
        })
        .await
    }

    /// Skip the writer only when every observation is stale or excluded by policy.
    fn can_skip_feed_batch(
        &self,
        observations: &[WorkshopObservation],
        index_policy: CatalogIndexPolicy,
        expected_search_generation: Option<u64>,
    ) -> anyhow::Result<bool> {
        if expected_search_generation
            .is_some_and(|generation| generation != self.search_restriction_generation())
        {
            return Ok(true);
        }
        let promote_catalog = index_policy == CatalogIndexPolicy::IndexInCatalog;
        let negatives = self.snapshot_negatives_for(observations);

        self.with_read_snapshot(|conn| {
            let mut lookup = conn.prepare_cached(
                "SELECT is_admin_override, catalog_indexed, status = 'active',
                        COALESCE(is_listed, 0), last_verified_at, steam_version
                 FROM workshop_items WHERE workshop_id = ?1",
            )?;
            for observation in observations {
                let wid = observation.outcome.workshop_id();
                if negatives.contains_key(&wid) {
                    return Ok(false);
                }
                let Ok(wid) = i64::try_from(wid.as_u64()) else {
                    return Ok(false);
                };
                let prior = lookup
                    .query_row([wid], |row| {
                        Ok((
                            row.bool_col(0)?,
                            row.bool_col(1)?,
                            row.bool_col(2)?,
                            row.bool_col(3)?,
                            row.rfc3339_or(4, DateTime::UNIX_EPOCH)?,
                            row.get::<_, Option<i64>>(5)?,
                        ))
                    })
                    .optional()?;
                let Some((
                    is_admin_override,
                    catalog_indexed,
                    active,
                    listed,
                    last_verified_at,
                    steam_version,
                )) = prior
                else {
                    return Ok(false);
                };
                if is_admin_override
                    || index_policy == CatalogIndexPolicy::InsertOnlyCache
                    || (index_policy == CatalogIndexPolicy::RefreshUnindexedCache
                        && catalog_indexed)
                {
                    continue;
                }
                let item = match &observation.outcome {
                    WorkshopFetchOutcome::Found { item }
                        if item.status != WorkshopItemStatus::PrivateOrUnavailable =>
                    {
                        item
                    }
                    _ => return Ok(false),
                };
                // Even an identical result must advance the observation timestamps.
                let observed_at = observation.observed_at();
                if observed_at > last_verified_at
                    && !is_stale_steam_version(steam_version, item.time_updated)
                {
                    return Ok(false);
                }
                if promote_catalog
                    && observation.listed
                    && item.status == WorkshopItemStatus::Active
                    && !catalog_indexed
                    && active
                    && listed
                {
                    return Ok(false);
                }
            }
            Ok(true)
        })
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
        expected_search_generation: Option<u64>,
        finish: impl FnOnce(&Transaction<'_>, UpstreamApplySummary) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let promote_catalog = index_policy == CatalogIndexPolicy::IndexInCatalog;
        // Negative observations for unknown IDs must take part in the same write ordering.
        self.with_upstream_write_tx(|tx, delta, pending_negatives| {
            let observations = if expected_search_generation
                .is_some_and(|generation| generation != self.search_restriction_generation())
            {
                &[]
            } else {
                observations
            };
            let negatives = self.snapshot_negatives_for(observations);
            let mut summary = UpstreamApplySummary::default();

            for observation in observations {
                let wid = observation.outcome.workshop_id();
                let observed_at = observation.observed_at();
                let existing = Self::get_item_tx(tx, wid)?;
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
                    prev.kind != RestrictionKind::UnlistedSearchOnly
                        && observed_at <= prev.observed_at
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
                                && prev.is_listed == Some(true)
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
                                ItemCountBucket::from_row(r, 0)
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

                        if let Some(prev) = existing.as_ref().filter(|prev| {
                            !changed
                                && Self::item_materially_unchanged(
                                    prev,
                                    item,
                                    observation.consumer_appid,
                                )
                        }) {
                            Self::touch_unchanged_item_tx(
                                tx,
                                prev,
                                observed_at,
                                next_listed,
                                next_vis_at,
                                next_steam_ver,
                                next_indexed,
                                observation.consumer_appid,
                                delta,
                            )?;
                        } else {
                            Self::upsert_item_tx(
                                tx,
                                item,
                                false,
                                true,
                                changed,
                                next_listed,
                                next_vis_at,
                                next_steam_ver,
                                next_indexed,
                                observation.consumer_appid,
                                delta,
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
                    tx,
                    wid,
                    existing.as_ref(),
                    latest_negative,
                    observed_at,
                    status,
                    source,
                    reason,
                    pending_negatives,
                    delta,
                )? {
                    summary.tombstoned += 1;
                }
            }

            finish(tx, summary)
        })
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
            |row| Ok((row.get(0)?, row.workshop_id(1)?)),
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}
