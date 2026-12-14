macro_rules! visibility_verified_epoch_sql {
    (
        indexed: $indexed:expr,
        status: $status:expr,
        not_override: $not_override:expr,
        listed: $listed:expr,
        epoch: $epoch:expr $(,)?
    ) => {
        concat!(
            "CASE WHEN (",
            $indexed,
            ") = 1 AND (",
            $status,
            ") = 'active' AND (",
            $not_override,
            ") AND ((",
            $listed,
            ") IS NULL OR (",
            $listed,
            ") = 1) THEN CASE WHEN (",
            $listed,
            ") IS NULL THEN 0 ELSE ",
            $epoch,
            " END ELSE NULL END"
        )
    };
}

macro_rules! private_metadata_dirty_sql {
    () => {
        "title IS NOT 'Workshop #' || workshop_id
         OR description IS NOT NULL
         OR creator_steam_id IS NOT NULL OR creator_name IS NOT NULL
         OR preview_url IS NOT NULL OR previews_json IS NOT '[]'
         OR file_url IS NOT NULL OR file_size IS NOT NULL
         OR time_created IS NOT NULL OR time_updated IS NOT NULL
         OR tags_json IS NOT '[]' OR collection_children_json IS NOT '[]'
         OR subscriptions IS NOT NULL OR favorites IS NOT NULL
         OR visibility_verified_epoch IS NOT NULL"
    };
}

mod admin_sync;
mod cancel;
mod codec;
mod counts;
mod items;
mod negative_cache;
mod pool;
mod schema;
mod search_index;
mod search_query;
#[cfg(test)]
mod tests;
mod types;
mod upstream_apply;

pub use cancel::{MigrationProgress, QueryAbortedError, QueryCancelToken};
pub use types::{CatalogIndexPolicy, StoredItemMeta, UpstreamApplySummary};

#[allow(unused_imports)]
pub(crate) use counts::{CachedCounts, DbSnapshotVersion};
pub(crate) use types::{
    is_stale_steam_version, OverlayItemMeta, RestrictionKind, RestrictionMarker,
};

pub(in crate::db) use schema::has_table;

use self::cancel::{CancelOnDrop, InterruptBinding, ProgressHandlerGuard};
use self::codec::{lock_unpoisoned, read_unpoisoned, write_unpoisoned};
use self::counts::{CountsCacheEntry, CountsDelta};
use self::pool::{
    is_sqlite_interrupted, open_configured_conn, query_data_version, AdminReadScopeGuard,
    ReaderGuard, ReaderPool, WriterGuard, IN_ADMIN_READ_SCOPE,
};
use l4a_protocol::WorkshopId;
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::Semaphore;

pub const DEFAULT_READER_POOL_SIZE: usize = crate::config::DEFAULT_DB_READ_POOL_SIZE;
pub(in crate::db) const WRITER_CACHE_KIB: i64 = -2048;
pub(in crate::db) const READER_CACHE_KIB: i64 = -1024;
pub(in crate::db) const WAL_JOURNAL_SIZE_LIMIT_BYTES: i64 = 32 * 1024 * 1024;
pub(in crate::db) const STMT_CACHE_CAPACITY: usize = 32;
pub(in crate::db) const SQLITE_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) const MAX_NEGATIVE_CACHE_ENTRIES: usize = 4096;
pub(crate) const STATE_INCREMENTAL_SCAN: &str = "incremental_scan";
pub(crate) const STATE_BACKFILL_CURSOR: &str = "backfill_cursor";
pub(crate) const STATE_BACKFILL_SYNCED_TOTAL: &str = "backfill_synced_total";
pub(crate) const STATE_REMOTE_WORKSHOP_TOTAL: &str = "remote_workshop_total";
pub(in crate::db) const STATE_DATA_MIGRATION_VERSION: &str = "data_migration_version";

pub struct ServerRepo {
    writer: Mutex<Connection>,
    data_version_probe_lock: Mutex<()>,
    pub(in crate::db) counts_compute_lock: Mutex<()>,
    readers: Option<ReaderPool>,
    admin_reader: Option<Mutex<Connection>>,
    read_gate: Arc<Semaphore>,
    admin_read_gate: Arc<Semaphore>,
    write_gate: Arc<Semaphore>,
    negative_cache: RwLock<HashMap<WorkshopId, RestrictionMarker>>,
    search_restriction_generation: AtomicU64,
    /// Even when idle; odd while `writer` is locked. Incremented on entry and exit.
    write_seq: AtomicU64,
    cached_counts: RwLock<Option<CountsCacheEntry>>,
}

impl ServerRepo {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        Self::open_with_pool_size(path, DEFAULT_READER_POOL_SIZE)
    }

    pub fn open_with_pool_size(path: &Path, reader_pool_size: usize) -> anyhow::Result<Self> {
        Self::open_with_pool_size_and_progress(path, reader_pool_size, None)
    }

    pub fn open_with_pool_size_and_progress(
        path: &Path,
        reader_pool_size: usize,
        progress: Option<&MigrationProgress>,
    ) -> anyhow::Result<Self> {
        if path == Path::new(":memory:") {
            return Self::open_in_memory();
        }
        let pool_size = reader_pool_size.clamp(1, 16);
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let writer = open_configured_conn(path, true)?;
        let mut repo = Self {
            writer: Mutex::new(writer),
            data_version_probe_lock: Mutex::new(()),
            counts_compute_lock: Mutex::new(()),
            readers: None,
            admin_reader: None,
            read_gate: Arc::new(Semaphore::new(pool_size)),
            admin_read_gate: Arc::new(Semaphore::new(1)),
            write_gate: Arc::new(Semaphore::new(1)),
            negative_cache: RwLock::new(HashMap::new()),
            search_restriction_generation: AtomicU64::new(0),
            write_seq: AtomicU64::new(0),
            cached_counts: RwLock::new(None),
        };
        repo.migrate_with_progress(progress)?;

        let mut reader_conns = Vec::with_capacity(pool_size);
        for _ in 0..pool_size {
            let reader = open_configured_conn(path, false)?;
            reader_conns.push(reader);
        }
        let admin_conn = open_configured_conn(path, false)?;
        repo.readers = Some(ReaderPool::new(reader_conns));
        repo.admin_reader = Some(Mutex::new(admin_conn));

        Ok(repo)
    }

    pub fn open_in_memory() -> anyhow::Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(SQLITE_BUSY_TIMEOUT)?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        conn.pragma_update(None, "cache_size", WRITER_CACHE_KIB)?;
        conn.set_prepared_statement_cache_capacity(STMT_CACHE_CAPACITY);
        let repo = Self {
            writer: Mutex::new(conn),
            data_version_probe_lock: Mutex::new(()),
            counts_compute_lock: Mutex::new(()),
            readers: None,
            admin_reader: None,
            read_gate: Arc::new(Semaphore::new(1)),
            admin_read_gate: Arc::new(Semaphore::new(1)),
            write_gate: Arc::new(Semaphore::new(1)),
            negative_cache: RwLock::new(HashMap::new()),
            search_restriction_generation: AtomicU64::new(0),
            write_seq: AtomicU64::new(0),
            cached_counts: RwLock::new(None),
        };
        repo.migrate_with_progress(None)?;
        Ok(repo)
    }

    pub fn reader_pool_size(&self) -> usize {
        self.readers.as_ref().map_or(1, |pool| pool.size)
    }

    #[cfg(test)]
    pub(crate) fn read_gate(&self) -> &Arc<Semaphore> {
        &self.read_gate
    }

    pub fn write_seq(&self) -> u64 {
        self.write_seq.load(Ordering::Acquire)
    }

    /// Acquires an async reader permit BEFORE entering `spawn_blocking` so slow disk I/O
    /// can never burst hundreds of OS threads waiting on `ReaderPool::checkout`.
    pub async fn read_async<T: Send + 'static>(
        self: &Arc<Self>,
        op: impl FnOnce(&ServerRepo) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let permit = Arc::clone(&self.read_gate)
            .acquire_owned()
            .await
            .map_err(|_| anyhow::anyhow!("数据库读取门控已关闭"))?;
        let repo = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            op(&repo)
        })
        .await?
    }

    /// Runs an administrative read on the dedicated `admin_reader` connection so public search
    /// or batch traffic can never starve the Catalog Admin Console on small reader pools.
    pub async fn read_admin_async<T: Send + 'static>(
        self: &Arc<Self>,
        op: impl FnOnce(&ServerRepo) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        if self.admin_reader.is_none() {
            return self.read_async(op).await;
        }
        let permit = Arc::clone(&self.admin_read_gate)
            .acquire_owned()
            .await
            .map_err(|_| anyhow::anyhow!("管理员数据库读取门控已关闭"))?;
        let repo = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let _scope = AdminReadScopeGuard::enter();
            op(&repo)
        })
        .await?
    }

    pub(crate) async fn run_cancellable_read<T: Send + 'static>(
        self: &Arc<Self>,
        extra_gate: Option<&Arc<Semaphore>>,
        admin_scope: bool,
        queue_wait: Duration,
        exec_timeout: Duration,
        op: impl FnOnce(&ServerRepo, &QueryCancelToken) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let use_admin_scope = admin_scope && self.admin_reader.is_some();
        let extra_gate = extra_gate.cloned();
        let read_gate = Arc::clone(if use_admin_scope {
            &self.admin_read_gate
        } else {
            &self.read_gate
        });
        let permits = tokio::time::timeout(queue_wait, async move {
            let extra_permit = match extra_gate {
                Some(gate) => Some(
                    gate.acquire_owned()
                        .await
                        .map_err(|_| QueryAbortedError::Busy)?,
                ),
                None => None,
            };
            let read_permit = read_gate
                .acquire_owned()
                .await
                .map_err(|_| QueryAbortedError::Busy)?;
            Ok::<_, QueryAbortedError>((extra_permit, read_permit))
        })
        .await
        .map_err(|_| anyhow::Error::new(QueryAbortedError::Busy))?
        .map_err(anyhow::Error::new)?;

        let cancel = QueryCancelToken::new();
        let mut cancel_guard = CancelOnDrop::new(cancel.clone());
        let repo = Arc::clone(self);
        let cancel_for_blocking = cancel.clone();
        // Hold permits inside the blocking closure so a timed-out or dropped HTTP request
        // cannot admit a new scan or spawn extra threads before SQLite unwinds and returns its reader.
        let handle = tokio::task::spawn_blocking(move || {
            let _permits = permits;
            let _scope = use_admin_scope.then(AdminReadScopeGuard::enter);
            op(&repo, &cancel_for_blocking)
        });

        match tokio::time::timeout(exec_timeout, handle).await {
            Ok(join_res) => {
                cancel_guard.disarm();
                join_res?
            }
            Err(_) => {
                cancel.cancel();
                cancel_guard.disarm();
                Err(QueryAbortedError::Timeout.into())
            }
        }
    }

    /// Acquires the single async writer permit BEFORE entering `spawn_blocking` so queued
    /// write batches wait as lightweight futures instead of piling up OS blocking threads.
    pub async fn write_async<T: Send + 'static>(
        self: &Arc<Self>,
        op: impl FnOnce(&ServerRepo) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let permit = Arc::clone(&self.write_gate)
            .acquire_owned()
            .await
            .map_err(|_| anyhow::anyhow!("数据库写入门控已关闭"))?;
        let repo = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            op(&repo)
        })
        .await?
    }

    fn lock_writer(&self) -> anyhow::Result<WriterGuard<'_>> {
        let conn = self
            .writer
            .lock()
            .map_err(|_| anyhow::anyhow!("数据库写入锁状态异常"))?;
        // Transition from even (idle) to odd (writer active).
        self.write_seq.fetch_add(1, Ordering::AcqRel);
        if self.readers.is_some() {
            let expected_version =
                read_unpoisoned(&self.cached_counts).map(|entry| entry.data_version);
            if let Some(expected) = expected_version {
                if query_data_version(&conn) != Some(expected) {
                    self.invalidate_counts_cache();
                }
            }
        }
        Ok(WriterGuard {
            conn,
            write_seq: &self.write_seq,
        })
    }

    fn lock_reader(&self) -> anyhow::Result<ReaderGuard<'_>> {
        if IN_ADMIN_READ_SCOPE.with(std::cell::Cell::get) {
            if let Some(ref admin_conn) = self.admin_reader {
                match admin_conn.try_lock() {
                    Ok(guard) => return Ok(ReaderGuard::Admin(guard)),
                    Err(std::sync::TryLockError::Poisoned(p)) => {
                        return Ok(ReaderGuard::Admin(p.into_inner()));
                    }
                    Err(std::sync::TryLockError::WouldBlock) => {}
                }
            }
        }
        match &self.readers {
            Some(pool) => pool.checkout(),
            None => {
                let conn = self
                    .writer
                    .lock()
                    .map_err(|_| anyhow::anyhow!("数据库写入锁状态异常"))?;
                Ok(ReaderGuard::Writer(conn))
            }
        }
    }

    pub(in crate::db) fn apply_counts_delta(&self, delta: CountsDelta) {
        let mut guard = write_unpoisoned(&self.cached_counts);
        if let Some(entry) = guard.as_mut() {
            delta.apply_to(&mut entry.counts);
        }
    }

    pub(in crate::db) fn invalidate_counts_cache(&self) {
        let mut guard = write_unpoisoned(&self.cached_counts);
        *guard = None;
    }

    fn external_data_version(&self) -> Option<i64> {
        if self.readers.is_none() {
            return Some(0);
        }
        // Serialize reader probes so concurrent reads do not fail `writer.try_lock()` against each
        // other, and tolerate the 1-instruction `write_seq` transition inside `lock_writer`/`Drop`.
        let _probe = lock_unpoisoned(&self.data_version_probe_lock);
        let seq = self.write_seq();
        if seq & 1 != 0 {
            return None;
        }
        let conn = loop {
            match self.writer.try_lock() {
                Ok(conn) => break conn,
                Err(std::sync::TryLockError::WouldBlock) => {
                    if self.write_seq() != seq {
                        return None;
                    }
                    std::thread::yield_now();
                }
                Err(std::sync::TryLockError::Poisoned(_)) => return None,
            }
        };
        if self.write_seq() != seq {
            return None;
        }
        query_data_version(&conn)
    }

    pub(crate) fn snapshot_version(&self) -> Option<DbSnapshotVersion> {
        let write_seq = self.write_seq();
        if write_seq & 1 != 0 {
            return None;
        }
        let data_version = self.external_data_version()?;
        (write_seq == self.write_seq()).then_some(DbSnapshotVersion::new(write_seq, data_version))
    }

    fn try_cached_counts(&self) -> Option<CountsCacheEntry> {
        let seq = self.write_seq();
        if seq & 1 != 0 {
            return None;
        }
        let entry = (*read_unpoisoned(&self.cached_counts))?;
        (self.external_data_version() == Some(entry.data_version) && self.write_seq() == seq)
            .then_some(entry)
    }

    fn with_read_snapshot<T>(
        &self,
        read: impl FnOnce(&Transaction<'_>) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let mut conn = self.lock_reader()?;
        let snapshot = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
        let result = read(&snapshot)?;
        snapshot.commit()?;
        Ok(result)
    }

    pub(crate) fn with_cancellable_read_snapshot<T>(
        &self,
        cancel: &QueryCancelToken,
        read: impl FnOnce(&Transaction<'_>) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        if cancel.is_cancelled() {
            return Err(QueryAbortedError::Cancelled.into());
        }
        let mut conn = self.lock_reader()?;
        if cancel.is_cancelled() {
            return Err(QueryAbortedError::Cancelled.into());
        }
        let snapshot = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
        // Drop order is binding -> progress_guard -> snapshot -> conn, ensuring both
        // `sqlite3_interrupt` and `sqlite3_progress_handler` are detached before
        // rollback/commit and before `conn` returns to `ReaderPool`.
        let progress_guard = ProgressHandlerGuard::install(&snapshot, cancel);
        let binding: InterruptBinding = cancel.bind(&snapshot)?;
        let result = read(&snapshot);
        drop(binding);
        drop(progress_guard);
        match result {
            Ok(value) => {
                if cancel.is_cancelled() {
                    drop(snapshot);
                    return Err(QueryAbortedError::Cancelled.into());
                }
                snapshot.commit()?;
                Ok(value)
            }
            Err(err) => {
                drop(snapshot);
                if cancel.is_cancelled() || is_sqlite_interrupted(&err) {
                    return Err(QueryAbortedError::Cancelled.into());
                }
                Err(err)
            }
        }
    }

    pub(in crate::db) fn with_immediate_tx<T, P>(
        &self,
        f: impl FnOnce(&Transaction<'_>) -> anyhow::Result<(T, P)>,
        after_commit: impl FnOnce(&Self, P),
    ) -> anyhow::Result<T> {
        let mut conn = self.lock_writer()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (result, post) = f(&tx)?;
        tx.commit()?;
        after_commit(self, post);
        Ok(result)
    }

    /// Internal write transaction helper that preserves `cached_counts` via explicit `CountsDelta`.
    pub(in crate::db) fn with_write_tx<T>(
        &self,
        f: impl FnOnce(&Transaction<'_>, &mut CountsDelta) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        self.with_immediate_tx(
            |tx| {
                let mut delta = CountsDelta::default();
                Ok((f(tx, &mut delta)?, delta))
            },
            Self::apply_counts_delta,
        )
    }

    pub(in crate::db) fn with_item_write_tx<T>(
        &self,
        wid: WorkshopId,
        f: impl FnOnce(&Transaction<'_>, &mut CountsDelta) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        self.with_immediate_tx(
            |tx| {
                let mut delta = CountsDelta::default();
                Ok((f(tx, &mut delta)?, delta))
            },
            |repo, delta| {
                repo.apply_counts_delta(delta);
                repo.clear_negative_marker(wid);
            },
        )
    }

    pub fn with_transaction<T>(
        &self,
        f: impl FnOnce(&Transaction<'_>) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        self.with_immediate_tx(
            |tx| Ok((f(tx)?, ())),
            |repo, ()| repo.invalidate_counts_cache(),
        )
    }
}
