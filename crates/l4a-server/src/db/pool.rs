use super::codec::lock_unpoisoned;
use super::{
    READER_CACHE_KIB, SQLITE_BUSY_TIMEOUT, STMT_CACHE_CAPACITY, WAL_JOURNAL_SIZE_LIMIT_BYTES,
    WRITER_CACHE_KIB,
};
use rusqlite::Connection;
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub(super) struct ReaderPool {
    pub(super) size: usize,
    idle: Mutex<Vec<Connection>>,
    available: Condvar,
}

impl ReaderPool {
    pub(super) fn new(conns: Vec<Connection>) -> Self {
        Self {
            size: conns.len(),
            idle: Mutex::new(conns),
            available: Condvar::new(),
        }
    }

    pub(super) fn checkout(&self) -> anyhow::Result<ReaderGuard<'_>> {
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
    pub(super) static IN_ADMIN_READ_SCOPE: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

pub(super) struct AdminReadScopeGuard(bool);

impl AdminReadScopeGuard {
    pub(super) fn enter() -> Self {
        let prev = IN_ADMIN_READ_SCOPE.with(|flag| flag.replace(true));
        Self(prev)
    }
}

impl Drop for AdminReadScopeGuard {
    fn drop(&mut self) {
        IN_ADMIN_READ_SCOPE.with(|flag| flag.set(self.0));
    }
}

pub(super) enum ReaderGuard<'a> {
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
                let mut idle = lock_unpoisoned(&pool.idle);
                idle.push(conn);
                pool.available.notify_one();
            }
        }
    }
}

pub(super) struct WriterGuard<'a> {
    pub(super) conn: MutexGuard<'a, Connection>,
    pub(super) write_seq: &'a AtomicU64,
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

pub(super) fn query_data_version(conn: &Connection) -> Option<i64> {
    let mut statement = conn.prepare_cached("PRAGMA data_version").ok()?;
    statement.query_row([], |row| row.get(0)).ok()
}

pub(super) fn is_sqlite_interrupted(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<rusqlite::Error>(),
            Some(rusqlite::Error::SqliteFailure(sqlite_err, _))
                if sqlite_err.code == rusqlite::ErrorCode::OperationInterrupted
        )
    })
}

pub(super) fn has_writable_sqlite_temp_dir() -> bool {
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

pub(super) fn open_configured_conn(path: &Path, is_writer: bool) -> anyhow::Result<Connection> {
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

pub(super) fn enable_wal(conn: &Connection) -> rusqlite::Result<()> {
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
