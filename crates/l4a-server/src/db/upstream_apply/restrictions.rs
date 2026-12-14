use crate::db::codec::workshop_id_to_i64;
use crate::db::counts::{CountsDelta, ItemCountBucket};
use crate::db::{
    is_stale_steam_version, RestrictionKind, RestrictionMarker, ServerRepo, StoredItemMeta,
};
use crate::upstream::WorkshopObservation;
use chrono::{DateTime, Utc};
use l4a_protocol::{MetadataSource, WorkshopFetchOutcome, WorkshopId, WorkshopItemStatus};
use rusqlite::{params, OptionalExtension, Transaction};
use std::collections::HashMap;

impl ServerRepo {
    /// Persist restrictions observed during Steam search without overwriting canonical metadata or inserting unknown unlisted items.
    pub(crate) fn persist_confirmed_restrictions(
        &self,
        observations: &[WorkshopObservation],
    ) -> anyhow::Result<()> {
        if observations.is_empty() {
            return Ok(());
        }
        self.with_upstream_write_tx(|tx, delta, pending_negatives| {
            let negatives = self.snapshot_negatives_for(observations);

            for observation in observations {
                let wid = observation.outcome.workshop_id();
                let observed_at = observation.observed_at();
                let existing = Self::get_item_tx(tx, wid)?;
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
                                    |r| ItemCountBucket::from_row(r, 0),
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
                            tx,
                            wid,
                            existing.as_ref(),
                            latest_negative,
                            observed_at,
                            item.status,
                            item.source,
                            "Steam CM 上游标记私密或不可用",
                            pending_negatives,
                            delta,
                        )?;
                    }
                    WorkshopFetchOutcome::Removed { source, reason, .. } => {
                        Self::apply_restricted_observation_tx(
                            tx,
                            wid,
                            existing.as_ref(),
                            latest_negative,
                            observed_at,
                            WorkshopItemStatus::Removed,
                            *source,
                            reason.as_deref().unwrap_or("Steam CM 上游标记已下架"),
                            pending_negatives,
                            delta,
                        )?;
                    }
                    WorkshopFetchOutcome::PrivateOrUnavailable { source, reason, .. } => {
                        Self::apply_restricted_observation_tx(
                            tx,
                            wid,
                            existing.as_ref(),
                            latest_negative,
                            observed_at,
                            WorkshopItemStatus::PrivateOrUnavailable,
                            *source,
                            reason.as_deref().unwrap_or("Steam CM 上游标记私密或不可用"),
                            pending_negatives,
                            delta,
                        )?;
                    }
                    WorkshopFetchOutcome::Found { .. } => {}
                }
            }
            Ok(())
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_restricted_observation_tx(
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
}
