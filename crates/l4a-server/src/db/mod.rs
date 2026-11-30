mod admin_sync;
mod items;
mod schema;
mod search_index;
mod search_query;
mod upstream_apply;

pub(crate) use search_query::RankedCatalogMatch;

use chrono::{DateTime, Utc};
use l4a_protocol::{
    CatalogStats, WorkshopFileType, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use rusqlite::{params, Connection, InterruptHandle, Transaction, TransactionBehavior};
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

pub const DEFAULT_READER_POOL_SIZE: usize = crate::config::DEFAULT_DB_READ_POOL_SIZE;
pub(super) const WRITER_CACHE_KIB: i64 = -2048;
const READER_CACHE_KIB: i64 = -1024;
const WAL_JOURNAL_SIZE_LIMIT_BYTES: i64 = 32 * 1024 * 1024;
const STMT_CACHE_CAPACITY: usize = 32;
const SQLITE_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) const MAX_NEGATIVE_CACHE_ENTRIES: usize = 4096;
pub(crate) const STATE_INCREMENTAL_SCAN: &str = "incremental_scan";
pub(crate) const STATE_BACKFILL_CURSOR: &str = "backfill_cursor";
pub(crate) const STATE_BACKFILL_SYNCED_TOTAL: &str = "backfill_synced_total";
pub(crate) const STATE_REMOTE_WORKSHOP_TOTAL: &str = "remote_workshop_total";
const STATE_DATA_MIGRATION_VERSION: &str = "data_migration_version";

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum QueryAbortedError {
    #[error("查询已取消")]
    Cancelled,
    #[error("查询执行超时")]
    Timeout,
    #[error("搜索服务繁忙，请稍后重试")]
    Busy,
}

/// Live startup migration phase reporter and cooperative shutdown token.
#[derive(Default)]
pub struct MigrationProgress {
    phase: RwLock<String>,
    aborted: AtomicBool,
}

impl MigrationProgress {
    pub fn new(initial: impl Into<String>) -> Arc<Self> {
        Arc::new(Self {
            phase: RwLock::new(initial.into()),
            aborted: AtomicBool::new(false),
        })
    }

    pub fn set(&self, msg: impl Into<String>) {
        let mut guard = match self.phase.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = msg.into();
    }

    pub fn get(&self) -> String {
        match self.phase.read() {
            Ok(g) => g.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    pub fn abort(&self) {
        self.aborted.store(true, Ordering::Release);
    }

    pub fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::Acquire)
    }
}

#[derive(Default)]
struct CancelState {
    cancelled: bool,
    interrupt: Option<InterruptHandle>,
}

/// Thread-safe cooperative and SQLite-interrupt cancellation token for long-running read queries.
#[derive(Clone, Default)]
pub struct QueryCancelToken {
    flag: Arc<AtomicBool>,
    state: Arc<Mutex<CancelState>>,
}

impl QueryCancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
        let mut state = match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        state.cancelled = true;
        // Invoke `sqlite3_interrupt` while still holding `state` so `InterruptBinding::drop`
        // cannot return the underlying connection to the pool before the interrupt finishes.
        if let Some(handle) = state.interrupt.take() {
            handle.interrupt();
        }
    }

    fn bind(&self, conn: &Connection) -> anyhow::Result<InterruptBinding> {
        let mut state = match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if state.cancelled || self.flag.load(Ordering::Acquire) {
            return Err(QueryAbortedError::Cancelled.into());
        }
        state.interrupt = Some(conn.get_interrupt_handle());
        Ok(InterruptBinding {
            state: Arc::clone(&self.state),
        })
    }
}

struct InterruptBinding {
    state: Arc<Mutex<CancelState>>,
}

impl Drop for InterruptBinding {
    fn drop(&mut self) {
        let mut state = match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        state.interrupt = None;
    }
}

/// Registers `sqlite3_progress_handler` so a cancel signal that fires between
/// statements (when SQLite clears `sqlite3_interrupt`) still aborts the next VDBE run.
struct ProgressHandlerGuard<'a> {
    conn: &'a Connection,
}

impl<'a> ProgressHandlerGuard<'a> {
    fn install(conn: &'a Connection, cancel: &QueryCancelToken) -> Self {
        const PROGRESS_HANDLER_VM_STEPS: std::ffi::c_int = 1_000;
        let flag = Arc::clone(&cancel.flag);
        conn.progress_handler(
            PROGRESS_HANDLER_VM_STEPS,
            Some(move || flag.load(Ordering::Acquire)),
        );
        Self { conn }
    }
}

impl Drop for ProgressHandlerGuard<'_> {
    fn drop(&mut self) {
        self.conn.progress_handler(0, None::<fn() -> bool>);
    }
}

struct ReaderPool {
    size: usize,
    idle: Mutex<Vec<Connection>>,
    available: Condvar,
}

impl ReaderPool {
    fn new(conns: Vec<Connection>) -> Self {
        Self {
            size: conns.len(),
            idle: Mutex::new(conns),
            available: Condvar::new(),
        }
    }

    fn checkout(&self) -> anyhow::Result<ReaderGuard<'_>> {
        let mut idle = self
            .idle
            .lock()
            .map_err(|_| anyhow::anyhow!("数据库读取池锁状态异常"))?;
        loop {
            if let Some(conn) = idle.pop() {
                return Ok(ReaderGuard::Pooled {
                    pool: self,
                    conn: Some(conn),
                });
            }
            idle = self
                .available
                .wait(idle)
                .map_err(|_| anyhow::anyhow!("数据库读取池条件变量异常"))?;
        }
    }
}

std::thread_local! {
    static IN_ADMIN_READ_SCOPE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct AdminReadScopeGuard(bool);

impl AdminReadScopeGuard {
    fn enter() -> Self {
        let prev = IN_ADMIN_READ_SCOPE.with(|flag| flag.replace(true));
        Self(prev)
    }
}

impl Drop for AdminReadScopeGuard {
    fn drop(&mut self) {
        IN_ADMIN_READ_SCOPE.with(|flag| flag.set(self.0));
    }
}

enum ReaderGuard<'a> {
    Pooled {
        pool: &'a ReaderPool,
        conn: Option<Connection>,
    },
    Admin(MutexGuard<'a, Connection>),
    Writer(MutexGuard<'a, Connection>),
}

impl Deref for ReaderGuard<'_> {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Pooled { conn, .. } => conn.as_ref().expect("pooled reader missing"),
            Self::Admin(guard) | Self::Writer(guard) => guard,
        }
    }
}

impl DerefMut for ReaderGuard<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            Self::Pooled { conn, .. } => conn.as_mut().expect("pooled reader missing"),
            Self::Admin(guard) | Self::Writer(guard) => guard,
        }
    }
}

impl Drop for ReaderGuard<'_> {
    fn drop(&mut self) {
        if let Self::Pooled { pool, conn } = self {
            if let Some(conn) = conn.take() {
                let mut idle = match pool.idle.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                idle.push(conn);
                pool.available.notify_one();
            }
        }
    }
}

struct WriterGuard<'a> {
    conn: MutexGuard<'a, Connection>,
    write_seq: &'a AtomicU64,
}

impl Deref for WriterGuard<'_> {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        &self.conn
    }
}

impl DerefMut for WriterGuard<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.conn
    }
}

impl Drop for WriterGuard<'_> {
    fn drop(&mut self) {
        // Transition from odd (writer active) to the next even generation before releasing `conn`.
        self.write_seq.fetch_add(1, Ordering::Release);
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct CachedCounts {
    pub stats: CatalogStats,
    pub public_items: u64,
    pub public_collections: u64,
    pub public_active_items: u64,
    pub public_active_collections: u64,
}

#[derive(Clone, Copy)]
struct CountsCacheEntry {
    data_version: i64,
    counts: CachedCounts,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct DbSnapshotVersion {
    write_seq: u64,
    data_version: i64,
}

impl DbSnapshotVersion {
    pub(crate) fn write_seq(self) -> u64 {
        self.write_seq
    }

    pub(crate) fn is_not_older_than(self, other: Self) -> bool {
        self.write_seq > other.write_seq
            || (self.write_seq == other.write_seq && self.data_version >= other.data_version)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ItemCountBucket {
    pub status: WorkshopItemStatus,
    pub file_type: WorkshopFileType,
    pub is_admin_override: bool,
    pub catalog_indexed: bool,
    pub is_listed: Option<bool>,
}

impl ItemCountBucket {
    pub(super) fn from_columns(
        status_raw: &str,
        file_type_raw: &str,
        is_override: i64,
        catalog_indexed: i64,
        is_listed: Option<i64>,
    ) -> Self {
        Self {
            status: parse_json_enum(status_raw, WorkshopItemStatus::Unknown),
            file_type: parse_json_enum(file_type_raw, WorkshopFileType::Item),
            is_admin_override: is_override != 0,
            catalog_indexed: catalog_indexed != 0,
            is_listed: is_listed.map(|v| v != 0),
        }
    }

    fn is_public(self) -> bool {
        self.catalog_indexed && self.is_listed == Some(true)
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub(super) struct CountsDelta {
    pub total_items: i64,
    pub active_items: i64,
    pub removed_items: i64,
    pub private_items: i64,
    pub collections_count: i64,
    pub overridden_items: i64,
    pub revisions_count: i64,
    pub audit_logs_count: i64,
    pub public_items: i64,
    pub public_collections: i64,
    pub public_active_items: i64,
    pub public_active_collections: i64,
}

impl CountsDelta {
    pub(super) fn record_item_change(
        &mut self,
        before: Option<ItemCountBucket>,
        after: Option<ItemCountBucket>,
    ) {
        if before == after {
            return;
        }
        if let Some(b) = before {
            self.add_bucket(b, -1);
        }
        if let Some(a) = after {
            self.add_bucket(a, 1);
        }
    }

    fn add_bucket(&mut self, b: ItemCountBucket, sign: i64) {
        self.total_items += sign;
        match b.status {
            WorkshopItemStatus::Active => self.active_items += sign,
            WorkshopItemStatus::Removed => self.removed_items += sign,
            WorkshopItemStatus::PrivateOrUnavailable => self.private_items += sign,
            WorkshopItemStatus::Unknown => {}
        }
        if b.file_type == WorkshopFileType::Collection {
            self.collections_count += sign;
        }
        if b.is_admin_override {
            self.overridden_items += sign;
        }
        if b.is_public() {
            match b.file_type {
                WorkshopFileType::Item => {
                    self.public_items += sign;
                    if b.status == WorkshopItemStatus::Active {
                        self.public_active_items += sign;
                    }
                }
                WorkshopFileType::Collection => {
                    self.public_collections += sign;
                    if b.status == WorkshopItemStatus::Active {
                        self.public_active_collections += sign;
                    }
                }
            }
        }
    }

    fn apply_to(self, counts: &mut CachedCounts) {
        fn add_signed(val: &mut u64, delta: i64) {
            if delta >= 0 {
                *val = val.saturating_add(delta as u64);
            } else {
                *val = val.saturating_sub(delta.unsigned_abs());
            }
        }
        add_signed(&mut counts.stats.total_items, self.total_items);
        add_signed(&mut counts.stats.active_items, self.active_items);
        add_signed(&mut counts.stats.removed_items, self.removed_items);
        add_signed(&mut counts.stats.private_items, self.private_items);
        add_signed(&mut counts.stats.collections_count, self.collections_count);
        add_signed(&mut counts.stats.overridden_items, self.overridden_items);
        add_signed(&mut counts.stats.revisions_count, self.revisions_count);
        add_signed(&mut counts.stats.audit_logs_count, self.audit_logs_count);
        add_signed(&mut counts.public_items, self.public_items);
        add_signed(&mut counts.public_collections, self.public_collections);
        add_signed(&mut counts.public_active_items, self.public_active_items);
        add_signed(
            &mut counts.public_active_collections,
            self.public_active_collections,
        );
    }
}

pub struct ServerRepo {
    writer: Mutex<Connection>,
    data_version_probe_lock: Mutex<()>,
    pub(super) counts_compute_lock: Mutex<()>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RestrictionKind {
    Removed,
    PrivateOrUnavailable,
    UnlistedSearchOnly,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RestrictionMarker {
    pub kind: RestrictionKind,
    pub observed_at: DateTime<Utc>,
    pub steam_version: Option<i64>,
}

pub(crate) fn is_stale_steam_version(cached: Option<i64>, incoming: Option<i64>) -> bool {
    cached
        .zip(incoming)
        .is_some_and(|(cached_ver, incoming_ver)| incoming_ver < cached_ver)
}

#[derive(Debug, Clone)]
pub struct StoredItemMeta {
    pub record: WorkshopItemRecord,
    pub is_admin_override: bool,
    pub last_verified_at: DateTime<Utc>,
    pub visibility_verified_at: DateTime<Utc>,
    pub removed_at: Option<DateTime<Utc>>,
    steam_version: Option<i64>,
    catalog_indexed: bool,
    pub is_listed: Option<bool>,
    pub(crate) consumer_appid: Option<u32>,
}

impl StoredItemMeta {
    pub(crate) fn is_in_public_catalog(&self) -> bool {
        self.catalog_indexed && self.is_listed == Some(true)
    }

    pub(super) fn count_bucket(&self) -> ItemCountBucket {
        ItemCountBucket {
            status: self.record.status,
            file_type: self.record.file_type,
            is_admin_override: self.is_admin_override,
            catalog_indexed: self.catalog_indexed,
            is_listed: self.is_listed,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct OverlayItemMeta {
    pub status: WorkshopItemStatus,
    pub is_admin_override: bool,
    pub visibility_verified_at: DateTime<Utc>,
    pub steam_version: Option<i64>,
    pub catalog_indexed: bool,
    pub is_listed: Option<bool>,
    pub creator_name: Option<String>,
    pub override_record: Option<WorkshopItemRecord>,
}

impl OverlayItemMeta {
    pub(crate) fn is_in_public_catalog(&self) -> bool {
        self.catalog_indexed && self.is_listed == Some(true)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogIndexPolicy {
    /// 仅写入或刷新按 ID 穿透缓存，不将未收录条目暴露到公开工坊首页与搜索。
    CacheOnly,
    /// Search can warm the by-ID cache while indexed metadata remains owned by catalog sync.
    RefreshUnindexedCache,
    /// 仅在本地尚无任何记录时以 `CacheOnly` 写入，避免非英文搜索预热覆盖英文主记录。
    InsertOnlyCache,
    /// 将公开条目纳入目录索引，供公开工坊首页与检索展示。
    IndexInCatalog,
}

#[derive(Debug, Default, Clone)]
pub struct UpstreamApplySummary {
    pub active_upserted: u64,
    /// Catalog promotions that preserved a newer cached snapshot.
    pub catalog_promoted: u64,
    pub tombstoned: u64,
    pub skipped_overrides: u64,
    pub skipped_stale: u64,
}

impl UpstreamApplySummary {
    pub(crate) fn active_written(&self) -> u64 {
        self.active_upserted + self.catalog_promoted
    }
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

    pub(crate) async fn run_cancellable_admin_read<T: Send + 'static>(
        self: &Arc<Self>,
        queue_wait: Duration,
        exec_timeout: Duration,
        op: impl FnOnce(&ServerRepo, &QueryCancelToken) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let use_admin_scope = self.admin_reader.is_some();
        let gate = if use_admin_scope {
            Arc::clone(&self.admin_read_gate)
        } else {
            Arc::clone(&self.read_gate)
        };
        let permit = tokio::time::timeout(queue_wait, gate.acquire_owned())
            .await
            .map_err(|_| anyhow::Error::new(QueryAbortedError::Busy))?
            .map_err(|_| anyhow::Error::new(QueryAbortedError::Busy))?;

        struct CancelOnDrop {
            token: QueryCancelToken,
            armed: bool,
        }
        impl Drop for CancelOnDrop {
            fn drop(&mut self) {
                if self.armed {
                    self.token.cancel();
                }
            }
        }

        let cancel = QueryCancelToken::new();
        let mut cancel_guard = CancelOnDrop {
            token: cancel.clone(),
            armed: true,
        };
        let repo = Arc::clone(self);
        let cancel_for_blocking = cancel.clone();
        let handle = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let _scope = use_admin_scope.then(AdminReadScopeGuard::enter);
            op(&repo, &cancel_for_blocking)
        });

        match tokio::time::timeout(exec_timeout, handle).await {
            Ok(join_res) => {
                cancel_guard.armed = false;
                join_res?
            }
            Err(_) => {
                cancel.cancel();
                cancel_guard.armed = false;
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
            let expected_version = self
                .cached_counts
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .map(|entry| entry.data_version);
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

    pub(super) fn clear_negative_marker(&self, wid: WorkshopId) {
        let mut negatives = match self.negative_cache.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        negatives.remove(&wid);
    }

    pub(super) fn apply_counts_delta(&self, delta: CountsDelta) {
        let mut guard = match self.cached_counts.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(entry) = guard.as_mut() {
            delta.apply_to(&mut entry.counts);
        }
    }

    pub(super) fn invalidate_counts_cache(&self) {
        let mut guard = match self.cached_counts.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = None;
    }

    fn external_data_version(&self) -> Option<i64> {
        if self.readers.is_none() {
            return Some(0);
        }
        // Serialize reader probes so concurrent reads do not fail `writer.try_lock()` against each
        // other, and tolerate the 1-instruction `write_seq` transition inside `lock_writer`/`Drop`.
        let _probe = match self.data_version_probe_lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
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
        (write_seq == self.write_seq()).then_some(DbSnapshotVersion {
            write_seq,
            data_version,
        })
    }

    fn try_cached_counts(&self) -> Option<CountsCacheEntry> {
        let seq = self.write_seq();
        if seq & 1 != 0 {
            return None;
        }
        let entry = (*self
            .cached_counts
            .read()
            .unwrap_or_else(|err| err.into_inner()))?;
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
        let binding = cancel.bind(&snapshot)?;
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

    /// Internal write transaction helper that preserves `cached_counts` via explicit `CountsDelta`.
    pub(super) fn with_write_tx<T>(
        &self,
        f: impl FnOnce(&Transaction<'_>, &mut CountsDelta) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let mut conn = self.lock_writer()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut delta = CountsDelta::default();
        let result = f(&tx, &mut delta)?;
        tx.commit()?;
        self.apply_counts_delta(delta);
        Ok(result)
    }

    pub(super) fn with_item_write_tx<T>(
        &self,
        wid: WorkshopId,
        f: impl FnOnce(&Transaction<'_>, &mut CountsDelta) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let mut conn = self.lock_writer()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut delta = CountsDelta::default();
        let result = f(&tx, &mut delta)?;
        tx.commit()?;
        self.apply_counts_delta(delta);
        self.clear_negative_marker(wid);
        Ok(result)
    }

    pub fn with_transaction<T>(
        &self,
        f: impl FnOnce(&Transaction<'_>) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let mut conn = self.lock_writer()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = f(&tx)?;
        tx.commit()?;
        self.invalidate_counts_cache();
        Ok(result)
    }
}

fn query_data_version(conn: &Connection) -> Option<i64> {
    let mut statement = conn.prepare_cached("PRAGMA data_version").ok()?;
    statement.query_row([], |row| row.get(0)).ok()
}

fn is_sqlite_interrupted(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<rusqlite::Error>(),
            Some(rusqlite::Error::SqliteFailure(sqlite_err, _))
                if sqlite_err.code == rusqlite::ErrorCode::OperationInterrupted
        )
    })
}

fn has_writable_sqlite_temp_dir() -> bool {
    #[cfg(unix)]
    {
        use std::ffi::{CString, OsString};
        use std::os::unix::ffi::OsStrExt;

        let mut candidates: Vec<OsString> = Vec::with_capacity(6);
        for var in ["SQLITE_TMPDIR", "TMPDIR"] {
            if let Some(val) = std::env::var_os(var) {
                if !val.is_empty() {
                    candidates.push(val);
                }
            }
        }
        for dir in ["/var/tmp", "/usr/tmp", "/tmp", "."] {
            candidates.push(OsString::from(dir));
        }
        candidates.into_iter().any(|dir| {
            let path = Path::new(&dir);
            if !path.is_dir() {
                return false;
            }
            let Ok(cstr) = CString::new(dir.as_bytes()) else {
                return false;
            };
            unsafe { libc::access(cstr.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
        })
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn open_configured_conn(path: &Path, is_writer: bool) -> anyhow::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(SQLITE_BUSY_TIMEOUT)?;
    if is_writer {
        enable_wal(&conn)?;
    }
    conn.pragma_update(None, "foreign_keys", "ON")?;
    // Prefer FILE temp_store so SQLite preserves its statement-subjournal spill threshold (64 KiB)
    // and sorter spill budget (`mxPmaSize`) instead of buffering entire large updates/indexes in RAM.
    if has_writable_sqlite_temp_dir() {
        conn.pragma_update(None, "temp_store", "FILE")?;
    } else {
        if is_writer {
            tracing::warn!(
                "No writable SQLite temp directory found (checked SQLITE_TMPDIR/TMPDIR/tmp/cwd); falling back to temp_store=MEMORY"
            );
        }
        conn.pragma_update(None, "temp_store", "MEMORY")?;
    }
    conn.pragma_update(None, "mmap_size", 0i64)?;
    if is_writer {
        // Administrative overrides and audit entries need to survive a power loss after commit.
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "cache_size", WRITER_CACHE_KIB)?;
        conn.pragma_update(None, "cache_spill", "ON")?;
        conn.pragma_update(None, "journal_size_limit", WAL_JOURNAL_SIZE_LIMIT_BYTES)?;
    } else {
        conn.pragma_update(None, "cache_size", READER_CACHE_KIB)?;
        conn.pragma_update(None, "query_only", "ON")?;
    }
    conn.set_prepared_statement_cache_capacity(STMT_CACHE_CAPACITY);
    Ok(conn)
}

fn enable_wal(conn: &Connection) -> rusqlite::Result<()> {
    let started = Instant::now();
    loop {
        match conn.pragma_update(None, "journal_mode", "WAL") {
            Err(err)
                if err.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy)
                    && started.elapsed() < SQLITE_BUSY_TIMEOUT =>
            {
                // A journal mode change can fail immediately during a lock upgrade,
                // even when the connection has a busy timeout.
                std::thread::sleep(Duration::from_millis(20));
            }
            result => return result,
        }
    }
}

fn has_column(conn: &Connection, table: &str, column: &str) -> anyhow::Result<bool> {
    let mut stmt = conn.prepare("SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2")?;
    Ok(stmt.exists(params![table, column])?)
}

fn has_table(conn: &Connection, table: &str) -> anyhow::Result<bool> {
    let mut stmt =
        conn.prepare("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1")?;
    Ok(stmt.exists(params![table])?)
}

fn has_index(conn: &Connection, index: &str) -> anyhow::Result<bool> {
    let mut stmt =
        conn.prepare("SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1")?;
    Ok(stmt.exists(params![index])?)
}

fn serialize_json_enum<T: serde::Serialize>(val: &T) -> String {
    serde_json::to_string(val)
        .unwrap_or_default()
        .trim_matches('"')
        .to_string()
}

fn parse_json_enum<T: serde::de::DeserializeOwned>(s: &str, fallback: T) -> T {
    serde_json::from_value(serde_json::Value::String(s.to_string())).unwrap_or(fallback)
}

fn parse_rfc3339_or_now(raw: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(raw)
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

fn parse_workshop_id_col(col: usize, raw: i64) -> rusqlite::Result<WorkshopId> {
    u64::try_from(raw)
        .ok()
        .and_then(|id| WorkshopId::new(id).ok())
        .ok_or_else(|| {
            rusqlite::Error::FromSqlConversionFailure(
                col,
                rusqlite::types::Type::Integer,
                format!("invalid workshop_id in SQLite row: {raw}").into(),
            )
        })
}

pub(super) fn workshop_id_to_i64(wid: WorkshopId) -> anyhow::Result<i64> {
    i64::try_from(wid.as_u64())
        .map_err(|_| anyhow::anyhow!("WorkshopId 超出 SQLite 整数范围: {wid}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_and_dependency_reads_share_a_wal_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let repo = ServerRepo::open(&dir.path().join("catalog.db")).unwrap();
        repo.with_transaction(|tx| {
            tx.execute_batch(
                "INSERT INTO workshop_items
                    (workshop_id, file_type, status, title, file_url, source, fetched_at, last_verified_at)
                 VALUES (1, 'item', 'active', 'Map', 'old-link', 'steam_kit', datetime('now'), datetime('now'));
                 INSERT INTO workshop_item_dependencies
                    (parent_workshop_id, dep_workshop_id, updated_at) VALUES (1, 10, datetime('now'));",
            )?;
            Ok(())
        }).unwrap();

        repo.with_read_snapshot(|snapshot| {
            let url: String = snapshot.query_row("SELECT file_url FROM workshop_items WHERE workshop_id = 1", [], |r| r.get(0))?;
            assert_eq!(url, "old-link");
            repo.with_transaction(|tx| {
                tx.execute_batch(
                    "UPDATE workshop_items SET file_url = 'new-link' WHERE workshop_id = 1;
                     UPDATE workshop_item_dependencies SET dep_workshop_id = 20 WHERE parent_workshop_id = 1;",
                )?;
                Ok(())
            })?;
            let item = ServerRepo::get_item_with_conn(snapshot, WorkshopId(1))?.unwrap().record;
            assert_eq!(item.file_url.as_deref(), Some("old-link"));
            assert_eq!(item.dependencies[0].workshop_id, WorkshopId(10));
            Ok(())
        }).unwrap();
        let item = repo.get_item(WorkshopId(1)).unwrap().unwrap().record;
        assert_eq!(item.file_url.as_deref(), Some("new-link"));
        assert_eq!(item.dependencies[0].workshop_id, WorkshopId(20));
    }

    #[test]
    fn reader_pool_isolates_slow_query_and_interrupt_recovers_connection() {
        use std::sync::atomic::AtomicUsize;
        use std::time::{Duration, Instant};

        let dir = tempfile::tempdir().unwrap();
        let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
        assert_eq!(repo.reader_pool_size(), DEFAULT_READER_POOL_SIZE);
        repo.with_transaction(|tx| {
            tx.execute(
                "INSERT INTO workshop_items
                    (workshop_id, file_type, status, title, source, fetched_at, last_verified_at, catalog_indexed, is_listed)
                 VALUES (42, 'item', 'active', 'Fast Item', 'steam_kit', datetime('now'), datetime('now'), 1, 1)",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        let slow_readers = DEFAULT_READER_POOL_SIZE - 1;
        let started = Arc::new(AtomicUsize::new(0));
        let mut tokens = Vec::new();
        let mut handles = Vec::new();

        for _ in 0..slow_readers {
            let repo = Arc::clone(&repo);
            let started = Arc::clone(&started);
            let token = QueryCancelToken::new();
            tokens.push(token.clone());
            handles.push(std::thread::spawn(move || {
                repo.with_cancellable_read_snapshot(&token, |snapshot| {
                    started.fetch_add(1, Ordering::Release);
                    let count: i64 = snapshot.query_row(
                        "WITH RECURSIVE cnt(x) AS (
                             SELECT 1
                             UNION ALL
                             SELECT x + 1 FROM cnt WHERE x < 100000000
                         )
                         SELECT COUNT(*) FROM cnt",
                        [],
                        |r| r.get(0),
                    )?;
                    Ok(count)
                })
            }));
        }

        let wait_start = Instant::now();
        while started.load(Ordering::Acquire) < slow_readers {
            assert!(
                wait_start.elapsed() < Duration::from_secs(5),
                "timed out waiting for slow reader threads to start"
            );
            std::thread::sleep(Duration::from_millis(5));
        }

        // Fast reads must run immediately on the remaining idle readers in the pool.
        let probe_start = Instant::now();
        assert_eq!(repo.total_items_count().unwrap(), 1);
        let item = repo.get_item(WorkshopId(42)).unwrap().unwrap().record;
        assert_eq!(item.title, "Fast Item");
        let stats = repo.stats().unwrap();
        assert_eq!(stats.total_items, 1);
        assert_eq!(stats.active_items, 1);
        assert!(
            probe_start.elapsed() < Duration::from_millis(500),
            "fast reads stalled behind slow readers: {:?}",
            probe_start.elapsed()
        );

        // Cancel all long-running queries and confirm immediate sqlite3_interrupt unwinding.
        let cancel_start = Instant::now();
        for token in &tokens {
            token.cancel();
        }
        for handle in handles {
            let err = handle
                .join()
                .expect("slow reader thread panicked")
                .expect_err("expected slow query to be interrupted");
            assert_eq!(
                err.downcast_ref::<QueryAbortedError>(),
                Some(&QueryAbortedError::Cancelled)
            );
        }
        assert!(
            cancel_start.elapsed() < Duration::from_secs(2),
            "interrupted queries took too long to exit: {:?}",
            cancel_start.elapsed()
        );

        // Reuse every reader in the pool to confirm no lingering interrupt or transaction state.
        for _ in 0..(DEFAULT_READER_POOL_SIZE * 2) {
            assert_eq!(repo.total_items_count().unwrap(), 1);
            assert_eq!(
                repo.get_item(WorkshopId(42)).unwrap().unwrap().record.title,
                "Fast Item"
            );
        }
    }

    #[test]
    fn cancellable_search_and_unbounded_sort_match_bounded_results() {
        let repo = ServerRepo::open_in_memory().unwrap();
        let now = Utc::now();
        for i in 1..=20u64 {
            let record = WorkshopItemRecord {
                workshop_id: WorkshopId(1000 + i),
                file_type: l4a_protocol::WorkshopFileType::Item,
                status: WorkshopItemStatus::Active,
                title: format!("BroadKeyword Map {i}"),
                description: None,
                creator_steam_id: None,
                creator_name: None,
                preview_url: None,
                previews: Vec::new(),
                file_url: None,
                file_size: None,
                time_created: Some(1_700_000_000 + i as i64),
                time_updated: Some(1_700_000_100 + ((21 - i) as i64)),
                tags: Vec::new(),
                dependencies: Vec::new(),
                collection_children: Vec::new(),
                subscriptions: Some(i * 10),
                favorites: None,
                source: l4a_protocol::MetadataSource::SteamKit,
                fetched_at: now,
            };
            repo.upsert_item(&record, false, true).unwrap();
        }

        for sort_name in ["subscriptions", "updated", "newest", "relevance", "title"] {
            let query = l4a_protocol::SearchQuery {
                query: Some("BroadKeyword".to_string()),
                tag: None,
                status: None,
                sort: Some(sort_name.to_string()),
                page: 1,
                page_size: 20,
                language: None,
                search_target: None,
                file_type: None,
            };

            let cancelled = QueryCancelToken::new();
            cancelled.cancel();
            let err = repo
                .search_cancellable(&query, true, &cancelled)
                .expect_err("pre-cancelled search must abort");
            assert_eq!(
                err.downcast_ref::<QueryAbortedError>(),
                Some(&QueryAbortedError::Cancelled)
            );

            let bounded = repo.search(&query, true).unwrap();
            let unbounded = repo
                .catalog_search_matches_with_exact_untyped(&query, None, &QueryCancelToken::new())
                .unwrap();
            let bounded_ids: Vec<_> = bounded.items.iter().map(|it| it.workshop_id).collect();
            let unbounded_ids: Vec<_> = unbounded.iter().map(|m| m.id).collect();
            assert_eq!(bounded_ids.len(), 20, "sort={sort_name}");
            assert_eq!(bounded_ids, unbounded_ids, "sort={sort_name}");

            let mut page2_query = query.clone();
            page2_query.page = 2;
            page2_query.page_size = 5;
            let page2 = repo.search(&page2_query, true).unwrap();
            let page2_ids: Vec<_> = page2.items.iter().map(|it| it.workshop_id).collect();
            assert_eq!(page2.total, 20, "sort={sort_name}");
            assert_eq!(page2_ids, unbounded_ids[5..10], "sort={sort_name} page 2");
        }
    }

    #[test]
    fn progress_handler_aborts_statement_started_after_cancel_signal() {
        use std::time::{Duration, Instant};

        let repo = ServerRepo::open_in_memory().unwrap();
        let token = QueryCancelToken::new();
        let started = Instant::now();
        let err = repo
            .with_cancellable_read_snapshot(&token, |snapshot| {
                // Cancel AFTER snapshot binding and BEFORE starting the SQLite statement:
                // SQLite clears `sqlite3_interrupt` when a new statement starts, so this
                // directly verifies `sqlite3_progress_handler` catches the cancellation.
                token.cancel();
                let count: i64 = snapshot.query_row(
                    "WITH RECURSIVE cnt(x) AS (
                         SELECT 1
                         UNION ALL
                         SELECT x + 1 FROM cnt WHERE x < 100000000
                     )
                     SELECT COUNT(*) FROM cnt",
                    [],
                    |r| r.get(0),
                )?;
                Ok(count)
            })
            .expect_err("progress handler must abort statement started after cancel");

        assert_eq!(
            err.downcast_ref::<QueryAbortedError>(),
            Some(&QueryAbortedError::Cancelled)
        );
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "progress handler took too long to abort: {:?}",
            started.elapsed()
        );
        // Verify the progress handler was uninstalled and subsequent reads succeed cleanly.
        assert_eq!(repo.total_items_count().unwrap(), 0);
    }

    #[test]
    fn poisoned_writer_does_not_hang_external_data_version_or_reader_stats() {
        use std::sync::mpsc;
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
        assert_eq!(repo.stats().unwrap().total_items, 0);

        let poison_repo = Arc::clone(&repo);
        let handle = std::thread::spawn(move || {
            let _ = poison_repo.with_transaction(|_| -> anyhow::Result<()> {
                panic!("simulated panic while holding writer mutex");
            });
        });
        assert!(handle.join().is_err());

        let (tx, rx) = mpsc::channel();
        let check_repo = Arc::clone(&repo);
        std::thread::spawn(move || {
            let ext = check_repo.external_data_version();
            let cached = check_repo.try_cached_stats();
            let stats = check_repo.stats().unwrap();
            let _ = tx.send((ext, cached, stats));
        });

        let (ext, cached, stats) = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("reader probe hung on poisoned writer mutex");
        assert!(ext.is_none());
        assert!(cached.is_none());
        assert_eq!(stats.total_items, 0);
    }

    #[test]
    fn wal_setup_retries_an_immediate_busy_error() {
        use std::sync::mpsc;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog.db");
        let mut reader = Connection::open(&path).unwrap();
        reader
            .execute_batch("CREATE TABLE sample (id INTEGER);")
            .unwrap();
        let snapshot = reader.transaction().unwrap();
        snapshot
            .query_row("SELECT COUNT(*) FROM sample", [], |r| r.get::<_, i64>(0))
            .unwrap();

        let (busy_tx, busy_rx) = mpsc::channel();
        let (result_tx, result_rx) = mpsc::channel();
        let writer = std::thread::spawn(move || {
            let conn = Connection::open(path).unwrap();
            conn.busy_timeout(Duration::ZERO).unwrap();
            let err = conn.pragma_update(None, "journal_mode", "WAL").unwrap_err();
            assert_eq!(
                err.sqlite_error_code(),
                Some(rusqlite::ErrorCode::DatabaseBusy)
            );
            busy_tx.send(()).unwrap();
            result_tx.send(enable_wal(&conn)).unwrap();
        });

        busy_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let before_release = result_rx.recv_timeout(Duration::from_millis(60));
        drop(snapshot);
        assert!(matches!(
            before_release,
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        result_rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
        writer.join().unwrap();
    }

    #[test]
    fn file_backed_connections_use_file_temp_store_and_restore_full_sync() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("catalog.db");
        let repo = ServerRepo::open(&db_path).unwrap();

        let writer = repo.writer.lock().unwrap();
        let writer_sync: i64 = writer
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .unwrap();
        let writer_temp_store: i64 = writer
            .query_row("PRAGMA temp_store", [], |r| r.get(0))
            .unwrap();
        drop(writer);
        assert_eq!(writer_sync, 2, "writer must restore synchronous=FULL (2)");
        if has_writable_sqlite_temp_dir() {
            assert_eq!(
                writer_temp_store, 1,
                "writer must use temp_store=FILE (1) when a writable temp dir exists"
            );
        }

        let reader = repo.lock_reader().unwrap();
        let reader_temp_store: i64 = reader
            .query_row("PRAGMA temp_store", [], |r| r.get(0))
            .unwrap();
        if has_writable_sqlite_temp_dir() {
            assert_eq!(
                reader_temp_store, 1,
                "reader must use temp_store=FILE (1) when a writable temp dir exists"
            );
        }
    }

    #[test]
    fn legacy_upgrade_migration_chunks_backfill_scrubs_private_and_resumes_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("legacy_upgrade.db");

        // Build an old-version (pre-visibility_verified_epoch, pre-data_migration_version) DB
        // spanning more than one 2000-row chunk so chunked boundaries are exercised.
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "PRAGMA journal_mode = WAL;
                 PRAGMA synchronous = OFF;
                 CREATE TABLE workshop_items (
                     workshop_id INTEGER PRIMARY KEY,
                     file_type TEXT NOT NULL,
                     status TEXT NOT NULL,
                     title TEXT NOT NULL,
                     description TEXT,
                     creator_steam_id TEXT,
                     creator_name TEXT,
                     preview_url TEXT,
                     previews_json TEXT NOT NULL DEFAULT '[]',
                     file_url TEXT,
                     file_size INTEGER,
                     time_created INTEGER,
                     time_updated INTEGER,
                     tags_json TEXT NOT NULL DEFAULT '[]',
                     collection_children_json TEXT NOT NULL DEFAULT '[]',
                     subscriptions INTEGER,
                     favorites INTEGER,
                     is_admin_override INTEGER NOT NULL DEFAULT 0,
                     source TEXT NOT NULL,
                     fetched_at TEXT NOT NULL,
                     removed_at TEXT,
                     last_verified_at TEXT NOT NULL,
                     visibility_verified_at TEXT,
                     is_listed INTEGER,
                     steam_version INTEGER,
                     catalog_indexed INTEGER NOT NULL DEFAULT 0,
                     consumer_appid INTEGER
                 );
                 CREATE INDEX idx_workshop_items_catalog_public
                     ON workshop_items(catalog_indexed, is_listed);
                 CREATE TABLE workshop_item_dependencies (
                     parent_workshop_id INTEGER NOT NULL,
                     dep_workshop_id INTEGER NOT NULL,
                     dep_title TEXT,
                     required INTEGER NOT NULL DEFAULT 1,
                     status TEXT NOT NULL DEFAULT 'active',
                     updated_at TEXT NOT NULL,
                     PRIMARY KEY (parent_workshop_id, dep_workshop_id),
                     FOREIGN KEY (parent_workshop_id) REFERENCES workshop_items(workshop_id) ON DELETE CASCADE
                 );
                 CREATE TABLE workshop_item_revisions (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     workshop_id INTEGER NOT NULL,
                     status TEXT NOT NULL,
                     title TEXT NOT NULL,
                     time_updated INTEGER,
                     dependencies_json TEXT NOT NULL,
                     source TEXT NOT NULL,
                     recorded_at TEXT NOT NULL
                 );
                 CREATE TABLE audit_log (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     workshop_id INTEGER,
                     actor TEXT NOT NULL,
                     action TEXT NOT NULL,
                     reason TEXT NOT NULL,
                     status TEXT,
                     time_updated INTEGER,
                     created_at TEXT NOT NULL
                 );
                 CREATE TABLE sync_state (
                     key TEXT PRIMARY KEY,
                     value TEXT NOT NULL
                 );
                 CREATE VIRTUAL TABLE workshop_items_fts USING fts5(
                     title_tokens, title_compact, title_pinyin,
                     creator_tokens, desc_tokens, desc_aliases,
                     tokenize = 'unicode61 remove_diacritics 0'
                 );
                 INSERT INTO sync_state (key, value) VALUES ('search_index_version', '2');",
            )
            .unwrap();

            let tx = conn.unchecked_transaction().unwrap();
            {
                let mut stmt = tx
                    .prepare(
                        "INSERT INTO workshop_items (
                             workshop_id, file_type, status, title, description, creator_name,
                             source, fetched_at, last_verified_at, visibility_verified_at,
                             is_listed, catalog_indexed, is_admin_override
                         ) VALUES (?1, 'item', ?2, ?3, ?4, ?5, ?6, '2026-11-28T00:00:00Z',
                                   '2026-11-28T00:00:00Z', ?7, ?8, ?9, ?10)",
                    )
                    .unwrap();
                // 2,400 listed active items (spans > 1 backfill chunk and > 2 FTS rebuild chunks).
                for i in 1..=2400i64 {
                    stmt.execute(params![
                        i,
                        "active",
                        format!("Chunked Map {i}"),
                        format!("Description for chunked item {i}"),
                        "Mapper",
                        "steam_kit",
                        "2026-11-28T00:00:00Z",
                        1i64,
                        1i64,
                        0i64,
                    ])
                    .unwrap();
                }
                // Unknown listing status -> epoch 0.
                stmt.execute(params![
                    3001i64,
                    "active",
                    "Null Listed",
                    Option::<String>::None,
                    Option::<String>::None,
                    "steam_kit",
                    Option::<String>::None,
                    Option::<i64>::None,
                    1i64,
                    0i64,
                ])
                .unwrap();
                // Cache-only item -> epoch NULL.
                stmt.execute(params![
                    3002i64,
                    "item",
                    "Cache Only",
                    Option::<String>::None,
                    Option::<String>::None,
                    "steam_kit",
                    "2026-11-28T00:00:00Z",
                    1i64,
                    0i64,
                    0i64,
                ])
                .unwrap();
                // Legacy admin override with is_admin_override = 0 -> must be fixed to 1 & epoch NULL.
                stmt.execute(params![
                    3003i64,
                    "active",
                    "Admin Legacy",
                    Option::<String>::None,
                    Option::<String>::None,
                    "admin_override",
                    "2026-11-28T00:00:00Z",
                    1i64,
                    1i64,
                    0i64,
                ])
                .unwrap();
                // Unscrubbed private tombstone -> must be scrubbed & deps cleared.
                stmt.execute(params![
                    3004i64,
                    "private_or_unavailable",
                    "Secret Private Title",
                    "Secret Private Description",
                    "Secret Author",
                    "steam_kit",
                    "2026-11-28T00:00:00Z",
                    0i64,
                    0i64,
                    0i64,
                ])
                .unwrap();
            }
            tx.execute(
                "INSERT INTO workshop_item_dependencies
                     (parent_workshop_id, dep_workshop_id, dep_title, updated_at)
                 VALUES (1, 3004, 'Secret Dep Title', '2026-11-28T00:00:00Z'),
                        (3004, 2, 'Outgoing Secret Dep', '2026-11-28T00:00:00Z')",
                [],
            )
            .unwrap();
            tx.commit().unwrap();
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                .unwrap();
        }

        // First open: runs chunked legacy migration.
        let repo = ServerRepo::open(&db_path).unwrap();
        {
            let conn = repo.lock_reader().unwrap();
            let active_backfilled: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM workshop_items
                     WHERE workshop_id BETWEEN 1 AND 2400
                       AND visibility_verified_epoch = unixepoch('2026-11-28T00:00:00Z')",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(active_backfilled, 2400);

            let null_listed_epoch: Option<i64> = conn
                .query_row(
                    "SELECT visibility_verified_epoch FROM workshop_items WHERE workshop_id = 3001",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(null_listed_epoch, Some(0));

            let cache_only_epoch: Option<i64> = conn
                .query_row(
                    "SELECT visibility_verified_epoch FROM workshop_items WHERE workshop_id = 3002",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(cache_only_epoch, None);

            let (override_flag, override_epoch): (i64, Option<i64>) = conn
                .query_row(
                    "SELECT is_admin_override, visibility_verified_epoch FROM workshop_items WHERE workshop_id = 3003",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(override_flag, 1);
            assert_eq!(override_epoch, None);

            let (priv_title, priv_desc): (String, Option<String>) = conn
                .query_row(
                    "SELECT title, description FROM workshop_items WHERE workshop_id = 3004",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(priv_title, "Workshop #3004");
            assert_eq!(priv_desc, None);

            let dep_title: Option<String> = conn
                .query_row(
                    "SELECT dep_title FROM workshop_item_dependencies WHERE parent_workshop_id = 1 AND dep_workshop_id = 3004",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(dep_title, None);
            let outgoing_priv_deps: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM workshop_item_dependencies WHERE parent_workshop_id = 3004",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(outgoing_priv_deps, 0);
            assert!(!has_index(&conn, "idx_workshop_items_catalog_public").unwrap());
            assert!(has_index(&conn, "idx_workshop_items_listing_recheck_v1").unwrap());
        }
        drop(repo);

        let wal_len = std::fs::metadata(format!("{}-wal", db_path.display()))
            .map(|m| m.len())
            .unwrap_or(0);
        assert_eq!(wal_len, 0, "migration must leave WAL truncated");

        // Simulate a crash mid-migration: half of visibility_verified_epoch still NULL,
        // missing completion marker, missing an index, and stale FTS index version.
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "UPDATE workshop_items SET visibility_verified_epoch = NULL WHERE workshop_id > 1200;
                 DELETE FROM sync_state WHERE key IN ('data_migration_version', 'search_index_version');
                 DROP INDEX idx_workshop_items_listing_recheck_v1;",
            )
            .unwrap();
        }

        // Reopen: resumes chunked backfill, recreates missing index, and runs multi-chunk FTS rebuild.
        let resumed = ServerRepo::open(&db_path).unwrap();
        {
            let conn = resumed.lock_reader().unwrap();
            let active_backfilled: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM workshop_items
                     WHERE workshop_id BETWEEN 1 AND 2400
                       AND visibility_verified_epoch = unixepoch('2026-11-28T00:00:00Z')",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(active_backfilled, 2400);
            assert!(has_index(&conn, "idx_workshop_items_listing_recheck_v1").unwrap());
        }
        // Verify items from both early and late chunks are searchable after chunked FTS rebuild.
        let first_hit = resumed
            .search(
                &l4a_protocol::SearchQuery {
                    query: Some("Chunked Map 1".into()),
                    page: 1,
                    page_size: 10,
                    ..Default::default()
                },
                true,
            )
            .unwrap();
        assert!(first_hit
            .items
            .iter()
            .any(|i| i.workshop_id == WorkshopId(1)));
        let last_hit = resumed
            .search(
                &l4a_protocol::SearchQuery {
                    query: Some("Chunked Map 2400".into()),
                    page: 1,
                    page_size: 10,
                    ..Default::default()
                },
                true,
            )
            .unwrap();
        assert!(last_hit
            .items
            .iter()
            .any(|i| i.workshop_id == WorkshopId(2400)));
        drop(resumed);

        // Third open exercises the zero-write fast path.
        let fast = ServerRepo::open(&db_path).unwrap();
        assert_eq!(fast.total_items_count().unwrap(), 2404);
    }

    #[test]
    fn legacy_pre_v2_column_backfills_chunk_and_clear_pending_markers() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("pre_v2.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE workshop_items (
                     workshop_id INTEGER PRIMARY KEY,
                     file_type TEXT NOT NULL,
                     status TEXT NOT NULL,
                     title TEXT NOT NULL,
                     description TEXT,
                     creator_steam_id TEXT,
                     creator_name TEXT,
                     preview_url TEXT,
                     file_url TEXT,
                     file_size INTEGER,
                     time_created INTEGER,
                     time_updated INTEGER,
                     tags_json TEXT NOT NULL DEFAULT '[]',
                     collection_children_json TEXT NOT NULL DEFAULT '[]',
                     subscriptions INTEGER,
                     favorites INTEGER,
                     source TEXT NOT NULL,
                     fetched_at TEXT NOT NULL,
                     removed_at TEXT,
                     last_verified_at TEXT NOT NULL
                 );
                 INSERT INTO workshop_items (
                     workshop_id, file_type, status, title, time_updated,
                     source, fetched_at, last_verified_at
                 ) VALUES
                     (10, 'item', 'active', 'Normal Legacy', 1700000100, 'steam_kit', '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z'),
                     (11, 'item', 'active', 'Admin Legacy', 1700000200, 'admin_override', '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z');",
            )
            .unwrap();
        }

        let repo = ServerRepo::open(&db_path).unwrap();
        let conn = repo.lock_reader().unwrap();
        let (normal_steam_ver, normal_override): (Option<i64>, i64) = conn
            .query_row(
                "SELECT steam_version, is_admin_override FROM workshop_items WHERE workshop_id = 10",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(normal_steam_ver, Some(1_700_000_100));
        assert_eq!(normal_override, 0);

        let (admin_steam_ver, admin_listed, admin_indexed, admin_vis_at): (
            Option<i64>,
            Option<i64>,
            i64,
            Option<String>,
        ) = conn
            .query_row(
                "SELECT steam_version, is_listed, catalog_indexed, visibility_verified_at
                 FROM workshop_items WHERE workshop_id = 11",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(admin_steam_ver, None);
        assert_eq!(admin_listed, Some(1));
        assert_eq!(admin_indexed, 1);
        assert_eq!(admin_vis_at.as_deref(), Some("2026-11-28T00:00:00Z"));

        let pending_markers: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sync_state
                 WHERE key IN ('migration_backfill_visibility_verified_at', 'migration_backfill_steam_version')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(pending_markers, 0);
    }
}
