use super::codec::{read_unpoisoned, write_unpoisoned};
use super::{RestrictionKind, RestrictionMarker, ServerRepo, MAX_NEGATIVE_CACHE_ENTRIES};
use crate::upstream::WorkshopObservation;
use chrono::{DateTime, Utc};
use l4a_protocol::{WorkshopId, WorkshopItemStatus};
use std::collections::HashMap;
use std::sync::atomic::Ordering;

impl ServerRepo {
    pub(super) fn snapshot_negatives_for(
        &self,
        observations: &[WorkshopObservation],
    ) -> HashMap<WorkshopId, RestrictionMarker> {
        let negatives = read_unpoisoned(&self.negative_cache);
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

    pub(super) fn apply_pending_negatives(
        &self,
        pending_negatives: HashMap<WorkshopId, Option<RestrictionMarker>>,
    ) {
        if pending_negatives.is_empty() {
            return;
        }
        let mut negatives = write_unpoisoned(&self.negative_cache);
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

    pub(super) fn clear_negative_marker(&self, wid: WorkshopId) {
        let mut negatives = write_unpoisoned(&self.negative_cache);
        negatives.remove(&wid);
    }

    pub(crate) fn negative_status(
        &self,
        wid: WorkshopId,
        ttl_secs: u64,
    ) -> Option<WorkshopItemStatus> {
        let entries = read_unpoisoned(&self.negative_cache);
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
        let entries = read_unpoisoned(&self.negative_cache);
        ids.iter()
            .filter_map(|id| entries.get(id).map(|marker| (*id, *marker)))
            .collect()
    }

    pub(crate) fn search_restriction_generation(&self) -> u64 {
        self.search_restriction_generation.load(Ordering::Acquire)
    }

    pub(crate) fn has_fresh_search_restriction(&self, wid: WorkshopId, ttl_secs: u64) -> bool {
        let entries = read_unpoisoned(&self.negative_cache);
        let Some(entry) = entries.get(&wid) else {
            return false;
        };
        let age = (Utc::now() - entry.observed_at).num_seconds().max(0) as u64;
        age < ttl_secs
    }
}
