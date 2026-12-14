mod backfill;
mod incremental;
mod read_through;
mod recheck;
#[cfg(test)]
mod tests;
mod worker;

use crate::config::CatalogConfigStore;
use crate::db::{
    DbSnapshotVersion, ServerRepo, STATE_BACKFILL_CURSOR, STATE_BACKFILL_SYNCED_TOTAL,
    STATE_INCREMENTAL_SCAN, STATE_REMOTE_WORKSHOP_TOTAL,
};
use crate::singleflight::Singleflight;
use crate::upstream::WorkshopUpstream;
use chrono::{DateTime, Utc};
use l4a_protocol::{CatalogSyncStatus, MetadataSource, WorkshopId, WorkshopItemRecord};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::sync::{Mutex, Notify};

// The desktop HTTP client gives the Catalog 15 seconds, including transfer.
pub(super) const PUBLIC_REFRESH_BUDGET: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub(super) struct SyncStateSnapshot {
    pub(super) version: Option<DbSnapshotVersion>,
    pub(super) high_water: Option<i64>,
    pub(super) backfill_cursor: Option<String>,
    pub(super) backfill_synced_total: u64,
    pub(super) remote_workshop_total: Option<u64>,
}

#[derive(Default)]
pub(super) struct SyncRuntimeMetrics {
    pub(super) incremental_running: bool,
    pub(super) last_incremental_at: Option<DateTime<Utc>>,
    pub(super) last_incremental_upserted: u64,
    pub(super) backfill_running: bool,
    pub(super) last_sync_error: Option<String>,
    pub(super) cached_state: Option<SyncStateSnapshot>,
}

pub struct CatalogSyncCoordinator {
    pub(super) config_store: Arc<CatalogConfigStore>,
    pub(super) repo: Arc<ServerRepo>,
    pub(super) upstream: Arc<dyn WorkshopUpstream>,
    pub(super) inflight: Singleflight<WorkshopId, Result<(), String>>,
    pub(super) metrics: StdMutex<SyncRuntimeMetrics>,
    pub(super) incremental_lock: Mutex<()>,
    pub(super) backfill_lock: Arc<Mutex<()>>,
    pub(super) wake_notify: Notify,
}

impl CatalogSyncCoordinator {
    pub fn new(
        config_store: Arc<CatalogConfigStore>,
        repo: Arc<ServerRepo>,
        upstream: Arc<dyn WorkshopUpstream>,
    ) -> Arc<Self> {
        Arc::new(Self {
            config_store,
            repo,
            upstream,
            inflight: Singleflight::default(),
            metrics: StdMutex::new(SyncRuntimeMetrics::default()),
            incremental_lock: Mutex::new(()),
            backfill_lock: Arc::new(Mutex::new(())),
            wake_notify: Notify::new(),
        })
    }

    pub fn notify_config_changed(&self) {
        self.wake_notify.notify_waiters();
    }

    pub(super) async fn db_call<T: Send + 'static>(
        &self,
        op: impl FnOnce(&ServerRepo) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        self.repo.read_async(op).await
    }

    pub(super) async fn db_write<T: Send + 'static>(
        &self,
        op: impl FnOnce(&ServerRepo) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        self.repo.write_async(op).await
    }

    pub async fn status(&self) -> anyhow::Result<CatalogSyncStatus> {
        let cfg_dto = self.config_store.get().sync.to_dto();
        let cached = self.metrics.lock().unwrap().cached_state.clone();
        let fast_hit = self.repo.snapshot_version().and_then(|cur| {
            cached
                .as_ref()
                .filter(|snap| snap.version == Some(cur))
                .cloned()
        });

        let snapshot = match fast_hit {
            Some(hit) => hit,
            None => {
                self.repo
                    .read_admin_async(move |repo| {
                        let before = repo.snapshot_version();
                        if let Some(cached) =
                            cached.filter(|snap| before.is_some() && snap.version == before)
                        {
                            return Ok(cached);
                        }

                        let [scan, cursor, synced, remote] = repo.get_sync_states([
                            STATE_INCREMENTAL_SCAN,
                            STATE_BACKFILL_CURSOR,
                            STATE_BACKFILL_SYNCED_TOTAL,
                            STATE_REMOTE_WORKSHOP_TOTAL,
                        ])?;
                        Ok(SyncStateSnapshot {
                            version: before
                                .filter(|&version| repo.snapshot_version() == Some(version)),
                            high_water: incremental::parse_incremental_scan(scan.as_deref())?
                                .checkpoint,
                            backfill_cursor: cursor,
                            backfill_synced_total: synced.and_then(|v| v.parse().ok()).unwrap_or(0),
                            remote_workshop_total: remote.and_then(|v| v.parse().ok()),
                        })
                    })
                    .await?
            }
        };

        let mut m = self.metrics.lock().unwrap();
        apply_cached_status_snapshot(&mut m, self.repo.write_seq(), &snapshot);
        Ok(CatalogSyncStatus {
            config: cfg_dto,
            incremental_running: m.incremental_running,
            last_incremental_at: m.last_incremental_at,
            last_incremental_upserted: m.last_incremental_upserted,
            high_water_time_updated: snapshot.high_water,
            backfill_running: m.backfill_running,
            backfill_cursor: snapshot.backfill_cursor,
            backfill_synced_total: snapshot.backfill_synced_total,
            remote_workshop_total: snapshot.remote_workshop_total,
            last_sync_error: m.last_sync_error.clone(),
        })
    }
}

pub(super) fn is_terminal_cursor(cursor: &str) -> bool {
    cursor.is_empty() || cursor.eq_ignore_ascii_case("done") || cursor.eq_ignore_ascii_case("null")
}

pub(super) fn apply_cached_status_snapshot(
    metrics: &mut SyncRuntimeMetrics,
    current_write_seq: u64,
    snapshot: &SyncStateSnapshot,
) {
    if snapshot.version.is_some_and(|version| {
        version.write_seq() == current_write_seq
            && metrics
                .cached_state
                .as_ref()
                .and_then(|cur| cur.version)
                .is_none_or(|cur| version.is_not_older_than(cur))
    }) {
        metrics.cached_state = Some(snapshot.clone());
    }
}

pub(super) fn is_stale(last_verified_at: DateTime<Utc>, ttl_secs: u64) -> bool {
    (Utc::now() - last_verified_at).num_seconds().max(0) as u64 >= ttl_secs
}

pub fn with_catalog_source(mut record: WorkshopItemRecord) -> WorkshopItemRecord {
    if record.source != MetadataSource::AdminOverride {
        record.source = MetadataSource::CatalogServer;
    }
    record
}
