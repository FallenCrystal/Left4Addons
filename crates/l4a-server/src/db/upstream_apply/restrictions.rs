use crate::db::codec::workshop_id_to_i64;
use crate::db::counts::{CountsDelta, ItemCountBucket};
use crate::db::{
    is_stale_steam_version, RestrictionKind, RestrictionMarker, ServerRepo, StoredItemMeta,
};
use crate::upstream::WorkshopObservation;
use l4a_protocol::{WorkshopFetchOutcome, WorkshopId, WorkshopItemStatus};
use rusqlite::{params, OptionalExtension, Transaction};
use std::collections::HashMap;

pub(super) struct ObservationFreshness {
    pub(super) latest_negative: Option<RestrictionMarker>,
    pub(super) stale_version: bool,
    pub(super) visibility_stale_on_existing: bool,
    pub(super) metadata_stale_on_existing: bool,
    pub(super) stale_negative: bool,
    pub(super) stale_hard_negative: bool,
    pub(super) stale_unlisted_marker: bool,
}

pub(super) fn check_observation_freshness(
    observation: &WorkshopObservation,
    existing: Option<&StoredItemMeta>,
    negatives: &HashMap<WorkshopId, RestrictionMarker>,
    pending_negatives: &HashMap<WorkshopId, Option<RestrictionMarker>>,
) -> ObservationFreshness {
    let wid = observation.outcome.workshop_id();
    let observed_at = observation.observed_at();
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
        .is_some_and(|prev| is_stale_steam_version(prev.steam_version, incoming_version))
        || latest_negative
            .is_some_and(|prev| is_stale_steam_version(prev.steam_version, incoming_version));
    let stale_negative = latest_negative.is_some_and(|prev| observed_at <= prev.observed_at);
    let stale_hard_negative = latest_negative.is_some_and(|prev| {
        prev.kind != RestrictionKind::UnlistedSearchOnly && observed_at <= prev.observed_at
    });
    let stale_unlisted_marker = existing.is_none()
        && latest_negative.is_some_and(|prev| {
            prev.kind == RestrictionKind::UnlistedSearchOnly && observed_at <= prev.observed_at
        });
    ObservationFreshness {
        latest_negative,
        stale_version,
        visibility_stale_on_existing: existing
            .is_some_and(|prev| observed_at <= prev.visibility_verified_at),
        metadata_stale_on_existing: existing
            .is_some_and(|prev| observed_at <= prev.last_verified_at),
        stale_negative,
        stale_hard_negative,
        stale_unlisted_marker,
    }
}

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
                let freshness = check_observation_freshness(
                    observation,
                    existing.as_ref(),
                    &negatives,
                    pending_negatives,
                );
                if freshness.visibility_stale_on_existing
                    || freshness.stale_negative
                    || freshness.stale_version
                {
                    continue;
                }

                if let WorkshopFetchOutcome::Found { item } = &observation.outcome {
                    if item.status == WorkshopItemStatus::Active && !observation.listed {
                        if let Some(prev) = existing.as_ref() {
                            let wid_i64 = workshop_id_to_i64(wid)?;
                            let before = prev.count_bucket();
                            let after = tx
                                .prepare_cached(concat!(
                                    "UPDATE workshop_items
                                     SET is_listed = 0,
                                         visibility_verified_at = ?2,
                                         visibility_verified_epoch = NULL,
                                         steam_version = COALESCE(?3, steam_version)
                                     WHERE workshop_id = ?1 AND is_admin_override = 0
                                     RETURNING ",
                                    item_bucket_columns!(),
                                ))?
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
                                        freshness
                                            .latest_negative
                                            .and_then(|prev| prev.steam_version)
                                    }),
                                }),
                            );
                        }
                        continue;
                    }
                }

                Self::apply_non_active_observation_tx(
                    tx,
                    observation,
                    existing.as_ref(),
                    freshness.latest_negative,
                    pending_negatives,
                    delta,
                )?;
            }
            Ok(())
        })
    }

    pub(super) fn apply_non_active_observation_tx(
        tx: &Transaction<'_>,
        observation: &WorkshopObservation,
        existing: Option<&StoredItemMeta>,
        latest_negative: Option<RestrictionMarker>,
        pending_negatives: &mut HashMap<WorkshopId, Option<RestrictionMarker>>,
        delta: &mut CountsDelta,
    ) -> anyhow::Result<Option<bool>> {
        let (status, source, reason) = match &observation.outcome {
            WorkshopFetchOutcome::Found { item }
                if item.status == WorkshopItemStatus::PrivateOrUnavailable =>
            {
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
            WorkshopFetchOutcome::Found { .. } => return Ok(None),
        };
        let wid = observation.outcome.workshop_id();
        let observed_at = observation.observed_at();
        if let Some(prev) = existing {
            Self::apply_tombstone_tx(tx, prev, observed_at, status, source, reason, delta)?;
            pending_negatives.insert(wid, None);
            Ok(Some(true))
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
            Ok(Some(false))
        }
    }
}
