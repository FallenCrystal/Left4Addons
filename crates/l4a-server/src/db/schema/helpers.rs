use crate::db::{MigrationProgress, WRITER_CACHE_KIB};
use rusqlite::{params, Connection};

const MIGRATION_WRITER_CACHE_KIB: i64 = -16_384;

/// Temporarily lowers WAL `synchronous` to `NORMAL` and raises the writer page cache while running
/// idempotent, resumable startup migration chunks so slow disks do not stall on per-chunk fsyncs
/// or B-tree cache thrashing, and unconditionally restores `synchronous = FULL` and `WRITER_CACHE_KIB` on drop.
pub(super) struct MigrationSyncGuard<'a> {
    conn: &'a mut Connection,
    restore_full: bool,
    restore_cache: bool,
}

impl<'a> MigrationSyncGuard<'a> {
    pub(super) fn enter(
        conn: &'a mut Connection,
        is_wal: bool,
        expand_cache: bool,
    ) -> anyhow::Result<Self> {
        if is_wal {
            conn.pragma_update(None, "synchronous", "NORMAL")?;
        }
        if expand_cache {
            conn.pragma_update(None, "cache_size", MIGRATION_WRITER_CACHE_KIB)?;
        }
        Ok(Self {
            conn,
            restore_full: is_wal,
            restore_cache: expand_cache,
        })
    }

    pub(super) fn conn_mut(&mut self) -> &mut Connection {
        self.conn
    }

    pub(super) fn restore(mut self) -> anyhow::Result<()> {
        if self.restore_cache {
            self.restore_cache = false;
            self.conn
                .pragma_update(None, "cache_size", WRITER_CACHE_KIB)?;
        }
        if self.restore_full {
            self.restore_full = false;
            self.conn.pragma_update(None, "synchronous", "FULL")?;
        }
        Ok(())
    }
}

impl Drop for MigrationSyncGuard<'_> {
    fn drop(&mut self) {
        if self.restore_cache {
            let _ = self
                .conn
                .pragma_update(None, "cache_size", WRITER_CACHE_KIB);
        }
        if self.restore_full {
            let _ = self.conn.pragma_update(None, "synchronous", "FULL");
        }
    }
}

pub(super) fn is_wal_mode(conn: &Connection) -> bool {
    conn.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))
        .map(|mode| mode.eq_ignore_ascii_case("wal"))
        .unwrap_or(false)
}

pub(in crate::db) fn passive_checkpoint(conn: &Connection, is_wal: bool) {
    if is_wal {
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
    }
}

pub(in crate::db) fn checkpoint_and_shrink(conn: &Connection, is_wal: bool) {
    if is_wal {
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
    let _ = conn.execute_batch("PRAGMA shrink_memory;");
}

pub(in crate::db) fn check_migration_aborted(
    progress: Option<&MigrationProgress>,
) -> anyhow::Result<()> {
    if progress.is_some_and(MigrationProgress::is_aborted) {
        anyhow::bail!("数据库启动迁移已响应停机信号中断");
    }
    Ok(())
}

pub(super) fn set_phase(progress: Option<&MigrationProgress>, msg: impl Into<String>) {
    if let Some(p) = progress {
        p.set(msg);
    }
}

pub(super) fn next_workshop_id_upper_bound(
    conn: &Connection,
    after: Option<i64>,
    limit: i64,
) -> anyhow::Result<(Option<i64>, u64)> {
    let (hi, count): (Option<i64>, i64) = match after {
        Some(prev) => conn.query_row(
            "SELECT MAX(workshop_id), COUNT(*) FROM (
                 SELECT workshop_id FROM workshop_items
                 WHERE workshop_id > ?1
                 ORDER BY workshop_id ASC
                 LIMIT ?2
             )",
            params![prev, limit],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?,
        None => conn.query_row(
            "SELECT MAX(workshop_id), COUNT(*) FROM (
                 SELECT workshop_id FROM workshop_items
                 ORDER BY workshop_id ASC
                 LIMIT ?1
             )",
            params![limit],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?,
    };
    Ok((hi, count.max(0) as u64))
}

pub(super) fn has_column(conn: &Connection, table: &str, column: &str) -> anyhow::Result<bool> {
    let mut stmt = conn.prepare("SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2")?;
    Ok(stmt.exists(params![table, column])?)
}

pub(in crate::db) fn has_table(conn: &Connection, table: &str) -> anyhow::Result<bool> {
    let mut stmt =
        conn.prepare("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1")?;
    Ok(stmt.exists(params![table])?)
}

pub(super) fn has_index(conn: &Connection, index: &str) -> anyhow::Result<bool> {
    let mut stmt =
        conn.prepare("SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1")?;
    Ok(stmt.exists(params![index])?)
}
