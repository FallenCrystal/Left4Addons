use super::CatalogSyncCoordinator;
use crate::db::{STATE_INCREMENTAL_SCAN, STATE_REMOTE_WORKSHOP_TOTAL};
use crate::upstream::{
    WorkshopObservation, MATCHING_FILE_TYPE_COLLECTIONS, MATCHING_FILE_TYPE_ITEMS,
    QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
};
use chrono::Utc;
use l4a_protocol::WorkshopFetchOutcome;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Default, Deserialize, Serialize)]
pub(super) struct IncrementalScan {
    pub(super) checkpoint: Option<i64>,
    pub(super) pending: Option<IncrementalPage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) bounded_bootstrap: Option<bool>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct IncrementalPage {
    pub(super) cursor: String,
    pub(super) newest: Option<i64>,
}

pub(super) fn parse_incremental_scan(raw: Option<&str>) -> anyhow::Result<IncrementalScan> {
    match raw {
        Some(raw) => Ok(serde_json::from_str(raw)?),
        None => Ok(IncrementalScan::default()),
    }
}

impl CatalogSyncCoordinator {
    async fn apply_incremental_outcomes(
        &self,
        outcomes: Vec<WorkshopObservation>,
    ) -> anyhow::Result<u64> {
        if outcomes.is_empty() {
            return Ok(0);
        }
        let outcomes = Arc::new(outcomes);
        let check_ref = Arc::clone(&outcomes);
        if self
            .db_call(move |repo| repo.can_skip_incremental_page(&check_ref))
            .await?
        {
            return Ok(0);
        }
        let summary = self
            .db_write(move |repo| repo.apply_upstream_outcomes(&outcomes))
            .await?;
        Ok(summary.active_written())
    }

    pub async fn run_incremental_once(self: &Arc<Self>) -> anyhow::Result<u64> {
        let coordinator = Arc::clone(self);
        tokio::spawn(async move { coordinator.run_incremental_job().await }).await?
    }

    async fn run_incremental_job(&self) -> anyhow::Result<u64> {
        let Ok(_guard) = self.incremental_lock.try_lock() else {
            return Ok(0);
        };
        {
            let mut m = self.metrics.lock().unwrap();
            m.incremental_running = true;
        }

        let res = self.run_incremental_inner().await;

        {
            let mut m = self.metrics.lock().unwrap();
            m.incremental_running = false;
            match &res {
                Ok(count) => {
                    m.last_incremental_at = Some(Utc::now());
                    m.last_incremental_upserted = *count;
                    m.last_sync_error = None;
                }
                Err(err) => {
                    m.last_sync_error = Some(err.to_string());
                }
            }
        }

        res
    }

    async fn run_incremental_inner(&self) -> anyhow::Result<u64> {
        let sync_cfg = self.config_store.get().sync;
        let [mut prev_raw_scan, remote_total] = self
            .db_call(|r| r.get_sync_states([STATE_INCREMENTAL_SCAN, STATE_REMOTE_WORKSHOP_TOTAL]))
            .await?;
        let mut scan = parse_incremental_scan(prev_raw_scan.as_deref())?;
        let mut prev_remote_total = remote_total.and_then(|v| v.parse::<u64>().ok());

        // A stored v2 cursor belongs to a historical scan. Persist that choice through a retry.
        let bounded_bootstrap = scan.checkpoint.is_none()
            && *scan.bounded_bootstrap.get_or_insert(scan.pending.is_none());
        let mut pending = scan.pending.take().unwrap_or(IncrementalPage {
            cursor: "*".into(),
            newest: None,
        });
        let mut total_upserted = 0;

        for step in 0..sync_cfg.incremental_pages_per_tick {
            let page = self
                .upstream
                .query_files(
                    QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
                    MATCHING_FILE_TYPE_ITEMS,
                    &pending.cursor,
                    50,
                )
                .await?;

            let mut page_newest: Option<i64> = None;
            let mut page_oldest: Option<i64> = None;
            for observation in &page.outcomes {
                if let WorkshopFetchOutcome::Found { item } = &observation.outcome {
                    if let Some(ts) = item.time_updated {
                        page_newest = Some(page_newest.map_or(ts, |cur| cur.max(ts)));
                        page_oldest = Some(page_oldest.map_or(ts, |cur| cur.min(ts)));
                    }
                }
            }
            // Keep the scan's upper bound once observed so newer arrivals are revisited.
            pending.newest = pending.newest.or(page_newest);

            // RankedByLastUpdatedDate is descending: once `page_oldest < checkpoint`, this page
            // has already crossed strictly past `checkpoint` (including all second-level ties).
            let past_boundary = page_oldest
                .zip(scan.checkpoint)
                .is_some_and(|(oldest, checkpoint)| oldest < checkpoint);
            total_upserted += self.apply_incremental_outcomes(page.outcomes).await?;

            let next = page.next_cursor.filter(|cursor| {
                !cursor.is_empty()
                    && !cursor.eq_ignore_ascii_case("done")
                    && !cursor.eq_ignore_ascii_case("null")
            });
            let stalled = !past_boundary
                && next
                    .as_deref()
                    .is_some_and(|cursor| cursor == pending.cursor || cursor == "*");
            // An initial window needs a valid timestamp before it can establish a checkpoint.
            let bootstrap_window_done = bounded_bootstrap
                && pending.newest.is_some()
                && step + 1 == sync_cfg.incremental_pages_per_tick
                && !stalled;

            if past_boundary || next.is_none() || bootstrap_window_done {
                scan.checkpoint = scan.checkpoint.max(pending.newest);
                if scan.checkpoint.is_some() {
                    scan.bounded_bootstrap = None;
                }
            } else if !stalled {
                // The per-tick page budget bounds the work while preserving the entire gap.
                scan.pending = next.map(|cursor| IncrementalPage {
                    cursor,
                    newest: pending.newest,
                });
            }
            // A stalled cursor is discarded so the next tick retries from the feed head.

            let value = serde_json::to_string(&scan)?;
            let scan_changed = prev_raw_scan.as_deref() != Some(value.as_str());
            let total_changed = page.total > 0 && prev_remote_total != Some(page.total);
            if scan_changed || total_changed {
                let value_to_write = value.clone();
                let page_total = page.total;
                self.db_write(move |r| {
                    if page_total > 0 && total_changed {
                        r.set_sync_states(&[
                            (STATE_INCREMENTAL_SCAN, &value_to_write),
                            (STATE_REMOTE_WORKSHOP_TOTAL, &page_total.to_string()),
                        ])
                    } else {
                        r.set_sync_state(STATE_INCREMENTAL_SCAN, &value_to_write)
                    }
                })
                .await?;
                prev_raw_scan = Some(value);
                if page.total > 0 {
                    prev_remote_total = Some(page.total);
                }
            }

            if stalled {
                anyhow::bail!("Steam CM 增量同步游标未前进");
            }
            match scan.pending.take() {
                Some(next) => pending = next,
                None => break,
            }
        }

        // 同步最新更新的合集第一页。
        if let Ok(col_page) = self
            .upstream
            .query_files(
                QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
                MATCHING_FILE_TYPE_COLLECTIONS,
                "*",
                30,
            )
            .await
        {
            total_upserted += self.apply_incremental_outcomes(col_page.outcomes).await?;
        }

        Ok(total_upserted)
    }
}
