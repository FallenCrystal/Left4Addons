use super::{CatalogSyncCoordinator, PUBLIC_REFRESH_BUDGET};
use crate::upstream::DETAILS_BATCH_SIZE;
use chrono::Utc;
use l4a_protocol::WorkshopId;
use std::sync::Arc;
use tokio::time::Instant;

impl CatalogSyncCoordinator {
    pub(super) async fn recheck_listings(
        self: &Arc<Self>,
        cursor: &mut Option<(i64, WorkshopId)>,
        ttl_secs: u64,
    ) -> anyhow::Result<()> {
        let after = *cursor;
        let recheck_age = i64::try_from(ttl_secs - ttl_secs / 3).unwrap_or(i64::MAX);
        let verified_before = Utc::now().timestamp().saturating_sub(recheck_age);
        let entries = self
            .db_call(move |repo| {
                let mut rows =
                    repo.listing_recheck_ids(after, verified_before, DETAILS_BATCH_SIZE)?;
                if rows.is_empty() && after.is_some() {
                    rows = repo.listing_recheck_ids(None, verified_before, DETAILS_BATCH_SIZE)?;
                }
                Ok(rows)
            })
            .await?;
        // Continue past failures so one inaccessible item never starves the rest of the cache.
        *cursor = if entries.len() == DETAILS_BATCH_SIZE {
            entries.last().copied()
        } else {
            None
        };
        if entries.is_empty() {
            return Ok(());
        }
        let ids: Vec<WorkshopId> = entries.into_iter().map(|(_, wid)| wid).collect();
        self.singleflight_refresh(&ids, Instant::now() + PUBLIC_REFRESH_BUDGET)
            .await
    }
}
