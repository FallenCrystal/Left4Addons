use super::CatalogSyncCoordinator;
use l4a_protocol::WorkshopId;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const LISTING_RECHECK_INTERVAL: Duration = Duration::from_secs(15);

impl CatalogSyncCoordinator {
    pub fn spawn_background_workers(self: &Arc<Self>) -> CancellationToken {
        let token = CancellationToken::new();
        let coordinator = self.clone();
        let feed_token = token.clone();

        tokio::spawn(async move {
            let mut last_inc = tokio::time::Instant::now()
                .checked_sub(Duration::from_secs(3600))
                .unwrap_or_else(tokio::time::Instant::now);
            let mut last_bf = last_inc;

            loop {
                let sync_cfg = coordinator.config_store.get().sync;
                let now = tokio::time::Instant::now();

                if sync_cfg.enable_incremental_sync
                    && now.duration_since(last_inc)
                        >= Duration::from_secs(sync_cfg.incremental_interval_secs.max(30))
                {
                    if let Err(err) = coordinator.run_incremental_once().await {
                        tracing::warn!(error = %err, "Background incremental sync failed");
                    }
                    last_inc = tokio::time::Instant::now();
                }

                if sync_cfg.enable_backfill
                    && now.duration_since(last_bf)
                        >= Duration::from_secs(sync_cfg.backfill_interval_secs.max(2))
                {
                    if let Err(err) = coordinator.run_backfill_step_once().await {
                        tracing::warn!(error = %err, "Background full cursor backfill failed");
                    }
                    last_bf = tokio::time::Instant::now();
                }

                tokio::select! {
                    _ = feed_token.cancelled() => break,
                    _ = coordinator.wake_notify.notified() => {},
                    _ = tokio::time::sleep(Duration::from_secs(2)) => {},
                }
            }
        });

        let coordinator = self.clone();
        let listing_token = token.clone();
        tokio::spawn(async move {
            let mut cursor: Option<(i64, WorkshopId)> = None;
            let mut interval = tokio::time::interval(LISTING_RECHECK_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

            loop {
                tokio::select! {
                    _ = listing_token.cancelled() => break,
                    _ = interval.tick() => {},
                }

                let ttl_secs = coordinator.config_store.get().sync.listing_recheck_ttl_secs;
                if let Err(err) = coordinator.recheck_listings(&mut cursor, ttl_secs).await {
                    tracing::warn!(error = %err, "Background public item verification did not complete");
                }
            }
        });

        token
    }
}
