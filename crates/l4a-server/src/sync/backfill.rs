use super::CatalogSyncCoordinator;
use crate::db::{STATE_BACKFILL_CURSOR, STATE_BACKFILL_SYNCED_TOTAL};
use crate::upstream::{MATCHING_FILE_TYPE_ITEMS, QUERY_TYPE_RANKED_BY_PUBLICATION_DATE};
use std::sync::Arc;

impl CatalogSyncCoordinator {
    pub async fn run_backfill_step_once(self: &Arc<Self>) -> anyhow::Result<u64> {
        let coordinator = Arc::clone(self);
        tokio::spawn(async move { coordinator.run_backfill_job().await }).await?
    }

    async fn run_backfill_job(&self) -> anyhow::Result<u64> {
        let Ok(_guard) = self.backfill_lock.try_lock() else {
            return Ok(0);
        };
        {
            let mut m = self.metrics.lock().unwrap();
            m.backfill_running = true;
        }

        let res = self.run_backfill_inner().await;

        {
            let mut m = self.metrics.lock().unwrap();
            m.backfill_running = false;
            match &res {
                Ok(Some(_)) => {
                    m.last_sync_error = None;
                }
                Ok(None) => {}
                Err(err) => {
                    m.last_sync_error = Some(err.to_string());
                }
            }
        }
        res.map(|count| count.unwrap_or(0))
    }

    async fn run_backfill_inner(&self) -> anyhow::Result<Option<u64>> {
        let batch_size = self
            .config_store
            .get()
            .sync
            .backfill_batch_size
            .clamp(1, 100);
        let cursor = self
            .db_call(|r| r.get_sync_state(STATE_BACKFILL_CURSOR))
            .await?
            .unwrap_or_else(|| "*".to_string());

        if cursor == "DONE" {
            return Ok(None);
        }

        let page = self
            .upstream
            .query_files(
                QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
                MATCHING_FILE_TYPE_ITEMS,
                &cursor,
                batch_size,
            )
            .await?;

        let next_cursor = page
            .next_cursor
            .map(|c| c.trim().to_string())
            .filter(|c| !is_terminal_or_stalled_cursor(c, &cursor))
            .unwrap_or_else(|| "DONE".to_string());
        let written = self
            .db_write(move |r| r.apply_backfill_page(&page.outcomes, &next_cursor, page.total))
            .await?;
        Ok(Some(written))
    }

    pub async fn reset_backfill_cursor(&self) -> anyhow::Result<()> {
        let guard = self.backfill_lock.clone().lock_owned().await;
        self.db_write(move |r| {
            let _guard = guard;
            r.set_sync_states(&[
                (STATE_BACKFILL_CURSOR, "*"),
                (STATE_BACKFILL_SYNCED_TOTAL, "0"),
            ])
        })
        .await
    }
}

fn is_terminal_or_stalled_cursor(next: &str, current: &str) -> bool {
    next.is_empty()
        || next == current
        || next == "*"
        || next.eq_ignore_ascii_case("done")
        || next.eq_ignore_ascii_case("null")
}
