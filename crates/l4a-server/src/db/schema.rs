use super::{
    has_column, has_index, has_table, ServerRepo, INSERT_SEARCH_DOCUMENT, STATE_BACKFILL_CURSOR,
    STATE_BACKFILL_SYNCED_TOTAL, STATE_DATA_MIGRATION_VERSION, STATE_INCREMENTAL_SCAN,
    STATE_SEARCH_INDEX_VERSION,
};
use crate::search::{self, SEARCH_INDEX_VERSION};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::time::Instant;

const CURRENT_DATA_MIGRATION_VERSION: &str = "3";
const STATE_LEGACY_BACKFILL_VISIBILITY_AT: &str = "migration_backfill_visibility_verified_at";
const STATE_LEGACY_BACKFILL_STEAM_VERSION: &str = "migration_backfill_steam_version";

const MIGRATION_CHUNK_ROWS: i64 = 2_000;
const MIGRATION_SCAN_CHUNK_ROWS: i64 = 5_000;
const MIGRATION_SCRUB_BATCH: usize = 500;
const MIGRATION_FTS_CHUNK_ROWS: i64 = 1_000;
const CHECKPOINT_EVERY_CHUNKS: usize = 8;
const LOG_PROGRESS_EVERY_ROWS: u64 = 20_000;

const BASE_TABLES: [&str; 5] = [
    "workshop_items",
    "workshop_item_dependencies",
    "workshop_item_revisions",
    "audit_log",
    "sync_state",
];

const REQUIRED_WORKSHOP_ITEM_COLUMNS: [&str; 8] = [
    "previews_json",
    "is_admin_override",
    "is_listed",
    "visibility_verified_at",
    "steam_version",
    "consumer_appid",
    "catalog_indexed",
    "visibility_verified_epoch",
];

const OBSOLETE_INDEXES: [&str; 4] = [
    "idx_workshop_items_catalog_public",
    "idx_workshop_items_status_updated",
    "idx_workshop_items_listed_updated_v1",
    "idx_workshop_items_listed_newest_v1",
];

const PRE_SCRUB_INDEXES: [(&str, &str); 2] = [
    (
        "idx_dependencies_child",
        "CREATE INDEX IF NOT EXISTS idx_dependencies_child
             ON workshop_item_dependencies(dep_workshop_id)",
    ),
    (
        "idx_workshop_items_status_ftype_v1",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_status_ftype_v1
             ON workshop_items(status, file_type)",
    ),
];

const REQUIRED_INDEXES: [(&str, &str); 13] = [
    (
        "idx_dependencies_child",
        "CREATE INDEX IF NOT EXISTS idx_dependencies_child
             ON workshop_item_dependencies(dep_workshop_id)",
    ),
    (
        "idx_revisions_wid",
        "CREATE INDEX IF NOT EXISTS idx_revisions_wid
             ON workshop_item_revisions(workshop_id, id DESC)",
    ),
    (
        "idx_audit_log_created",
        "CREATE INDEX IF NOT EXISTS idx_audit_log_created
             ON audit_log(id DESC)",
    ),
    (
        "idx_workshop_items_file_type",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_file_type
             ON workshop_items(file_type)",
    ),
    (
        "idx_workshop_items_subscriptions",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_subscriptions
             ON workshop_items(subscriptions DESC)",
    ),
    (
        "idx_workshop_items_status_ftype_v1",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_status_ftype_v1
             ON workshop_items(status, file_type)",
    ),
    (
        "idx_workshop_items_status_updated_v2",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_status_updated_v2
             ON workshop_items(status, COALESCE(time_updated, 0) DESC, workshop_id DESC)",
    ),
    (
        "idx_workshop_items_admin_updated_v1",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_admin_updated_v1
             ON workshop_items(COALESCE(time_updated, 0) DESC, workshop_id DESC)",
    ),
    (
        "idx_workshop_items_listed_updated_v2",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_listed_updated_v2
             ON workshop_items(
                 file_type,
                 COALESCE(time_updated, 0) DESC,
                 workshop_id DESC
             ) WHERE catalog_indexed = 1 AND is_listed = 1",
    ),
    (
        "idx_workshop_items_listed_newest_v2",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_listed_newest_v2
             ON workshop_items(
                 file_type,
                 COALESCE(time_created, 0) DESC,
                 workshop_id DESC
             ) WHERE catalog_indexed = 1 AND is_listed = 1",
    ),
    (
        "idx_workshop_items_listing_recheck_v1",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_listing_recheck_v1
             ON workshop_items(visibility_verified_epoch ASC, workshop_id ASC)
             WHERE visibility_verified_epoch IS NOT NULL",
    ),
    (
        "idx_workshop_items_catalog_public_v2",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_catalog_public_v2
             ON workshop_items(
                 catalog_indexed,
                 is_listed,
                 file_type,
                 COALESCE(subscriptions, 0) DESC,
                 workshop_id ASC
             )",
    ),
    (
        "idx_workshop_items_catalog_relevance_v1",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_catalog_relevance_v1
             ON workshop_items(
                 catalog_indexed,
                 is_listed,
                 file_type,
                 COALESCE(subscriptions, 0) DESC,
                 COALESCE(time_updated, 0) DESC,
                 workshop_id ASC
             )",
    ),
];

/// Temporarily lowers WAL `synchronous` to `NORMAL` while running idempotent, resumable
/// startup migration chunks so slow disks do not stall on per-chunk fsyncs, and unconditionally
/// restores `synchronous = FULL` on drop.
struct MigrationSyncGuard<'a> {
    conn: &'a mut Connection,
    restore_full: bool,
}

impl<'a> MigrationSyncGuard<'a> {
    fn enter(conn: &'a mut Connection, is_wal: bool) -> anyhow::Result<Self> {
        if is_wal {
            conn.pragma_update(None, "synchronous", "NORMAL")?;
        }
        Ok(Self {
            conn,
            restore_full: is_wal,
        })
    }

    fn conn_mut(&mut self) -> &mut Connection {
        self.conn
    }

    fn restore(mut self) -> anyhow::Result<()> {
        if self.restore_full {
            self.restore_full = false;
            self.conn.pragma_update(None, "synchronous", "FULL")?;
        }
        Ok(())
    }
}

impl Drop for MigrationSyncGuard<'_> {
    fn drop(&mut self) {
        if self.restore_full {
            let _ = self.conn.pragma_update(None, "synchronous", "FULL");
        }
    }
}

fn is_wal_mode(conn: &Connection) -> bool {
    conn.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))
        .map(|mode| mode.eq_ignore_ascii_case("wal"))
        .unwrap_or(false)
}

fn checkpoint_and_shrink(conn: &Connection, is_wal: bool) {
    if is_wal {
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
    let _ = conn.execute_batch("PRAGMA shrink_memory;");
}

fn read_sync_state(conn: &Connection, key: &str) -> anyhow::Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM sync_state WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()?)
}

fn next_workshop_id_upper_bound(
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

impl ServerRepo {
    pub(super) fn migrate(&self) -> anyhow::Result<()> {
        let mut writer = self.lock_writer()?;
        if Self::migration_is_up_to_date(&writer)? {
            return Ok(());
        }

        let started = Instant::now();
        let is_wal = is_wal_mode(&writer);
        let announce = has_table(&writer, "workshop_items")?
            && writer
                .query_row("SELECT EXISTS(SELECT 1 FROM workshop_items)", [], |r| {
                    r.get::<_, bool>(0)
                })
                .unwrap_or(false);
        if announce {
            tracing::info!("Running catalog SQLite migration in bounded chunks...");
        }

        // Reclaim any oversized leftover WAL from a previously interrupted upgrade attempt first.
        checkpoint_and_shrink(&writer, is_wal);

        let mut guard = MigrationSyncGuard::enter(&mut writer, is_wal)?;
        Self::create_base_tables(guard.conn_mut())?;

        let (legacy_schema_altered, added_visibility_epoch) =
            Self::migrate_columns(guard.conn_mut())?;
        Self::run_pending_legacy_column_backfills(guard.conn_mut(), is_wal, announce)?;
        Self::drop_obsolete_indexes(guard.conn_mut(), is_wal, announce)?;

        let index_current = Self::search_index_is_current(guard.conn_mut())?;
        let data_mig_version = read_sync_state(guard.conn_mut(), STATE_DATA_MIGRATION_VERSION)?;
        let data_migration_needed = data_mig_version.as_deref()
            != Some(CURRENT_DATA_MIGRATION_VERSION)
            || legacy_schema_altered
            || added_visibility_epoch
            || !index_current;

        if data_migration_needed {
            Self::ensure_indexes(guard.conn_mut(), &PRE_SCRUB_INDEXES, is_wal, announce)?;
            Self::fix_admin_override_flags_chunked(guard.conn_mut(), is_wal)?;
            Self::scrub_private_details_chunked(guard.conn_mut(), index_current, is_wal, announce)?;
            Self::backfill_visibility_verified_epoch_chunked(guard.conn_mut(), is_wal, announce)?;
        }

        Self::ensure_indexes(guard.conn_mut(), &REQUIRED_INDEXES, is_wal, announce)?;

        if !index_current {
            Self::rebuild_search_index_chunked(guard.conn_mut(), is_wal, announce)?;
        }

        if data_migration_needed {
            let tx = guard
                .conn_mut()
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute(
                "INSERT INTO sync_state (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![STATE_DATA_MIGRATION_VERSION, CURRENT_DATA_MIGRATION_VERSION],
            )?;
            tx.commit()?;
        }

        guard.restore()?;
        checkpoint_and_shrink(&writer, is_wal);
        crate::purge_allocator_pages();
        drop(writer);
        self.invalidate_counts_cache();

        if announce {
            tracing::info!(
                elapsed_ms = started.elapsed().as_millis() as u64,
                "Catalog SQLite migration completed"
            );
        }
        Ok(())
    }

    fn migration_is_up_to_date(conn: &Connection) -> anyhow::Result<bool> {
        for table in BASE_TABLES {
            if !has_table(conn, table)? {
                return Ok(false);
            }
        }
        for col in REQUIRED_WORKSHOP_ITEM_COLUMNS {
            if !has_column(conn, "workshop_items", col)? {
                return Ok(false);
            }
        }
        if has_column(conn, "workshop_item_revisions", "trust_score")? {
            return Ok(false);
        }
        if read_sync_state(conn, STATE_LEGACY_BACKFILL_VISIBILITY_AT)?.is_some()
            || read_sync_state(conn, STATE_LEGACY_BACKFILL_STEAM_VERSION)?.is_some()
        {
            return Ok(false);
        }
        if read_sync_state(conn, STATE_DATA_MIGRATION_VERSION)?.as_deref()
            != Some(CURRENT_DATA_MIGRATION_VERSION)
        {
            return Ok(false);
        }
        if !Self::search_index_is_current(conn)? {
            return Ok(false);
        }
        for name in OBSOLETE_INDEXES {
            if has_index(conn, name)? {
                return Ok(false);
            }
        }
        for (name, _) in REQUIRED_INDEXES {
            if !has_index(conn, name)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn create_base_tables(conn: &mut Connection) -> anyhow::Result<()> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS workshop_items (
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
                consumer_appid INTEGER,
                visibility_verified_epoch INTEGER
            );

            CREATE TABLE IF NOT EXISTS workshop_item_dependencies (
                parent_workshop_id INTEGER NOT NULL,
                dep_workshop_id INTEGER NOT NULL,
                dep_title TEXT,
                required INTEGER NOT NULL DEFAULT 1,
                status TEXT NOT NULL DEFAULT 'active',
                updated_at TEXT NOT NULL,
                PRIMARY KEY (parent_workshop_id, dep_workshop_id),
                FOREIGN KEY (parent_workshop_id) REFERENCES workshop_items(workshop_id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS workshop_item_revisions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                workshop_id INTEGER NOT NULL,
                status TEXT NOT NULL,
                title TEXT NOT NULL,
                time_updated INTEGER,
                dependencies_json TEXT NOT NULL,
                source TEXT NOT NULL,
                recorded_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS audit_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                workshop_id INTEGER,
                actor TEXT NOT NULL,
                action TEXT NOT NULL,
                reason TEXT NOT NULL,
                status TEXT,
                time_updated INTEGER,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS sync_state (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            "#,
        )?;
        tx.commit()?;
        Ok(())
    }

    fn migrate_columns(conn: &mut Connection) -> anyhow::Result<(bool, bool)> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut legacy_schema_altered = false;
        let mut added_visibility_epoch = false;

        if !has_column(&tx, "workshop_items", "previews_json")? {
            tx.execute(
                "ALTER TABLE workshop_items ADD COLUMN previews_json TEXT NOT NULL DEFAULT '[]'",
                [],
            )?;
            legacy_schema_altered = true;
        }
        if !has_column(&tx, "workshop_items", "is_admin_override")? {
            tx.execute(
                "ALTER TABLE workshop_items ADD COLUMN is_admin_override INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
            legacy_schema_altered = true;
        }
        if !has_column(&tx, "workshop_items", "is_listed")? {
            tx.execute(
                "ALTER TABLE workshop_items ADD COLUMN is_listed INTEGER",
                [],
            )?;
            tx.execute(
                "UPDATE workshop_items SET is_listed = 1
                 WHERE is_admin_override = 1 OR source = 'admin_override'",
                [],
            )?;
            legacy_schema_altered = true;
        }
        if !has_column(&tx, "workshop_items", "visibility_verified_at")? {
            tx.execute(
                "ALTER TABLE workshop_items ADD COLUMN visibility_verified_at TEXT",
                [],
            )?;
            tx.execute(
                "INSERT INTO sync_state (key, value) VALUES (?1, '1')
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![STATE_LEGACY_BACKFILL_VISIBILITY_AT],
            )?;
            legacy_schema_altered = true;
        }
        if !has_column(&tx, "workshop_items", "steam_version")? {
            tx.execute(
                "ALTER TABLE workshop_items ADD COLUMN steam_version INTEGER",
                [],
            )?;
            tx.execute(
                "INSERT INTO sync_state (key, value) VALUES (?1, '1')
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![STATE_LEGACY_BACKFILL_STEAM_VERSION],
            )?;
            legacy_schema_altered = true;
        }
        if !has_column(&tx, "workshop_items", "consumer_appid")? {
            tx.execute(
                "ALTER TABLE workshop_items ADD COLUMN consumer_appid INTEGER",
                [],
            )?;
        }
        if !has_column(&tx, "workshop_items", "catalog_indexed")? {
            tx.execute(
                "ALTER TABLE workshop_items ADD COLUMN catalog_indexed INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
            // The legacy cache recorded no per-item catalog provenance beyond admin overrides.
            tx.execute(
                "UPDATE workshop_items SET catalog_indexed = 1
                 WHERE is_admin_override = 1 OR source = 'admin_override'",
                [],
            )?;
            tx.execute(
                "DELETE FROM sync_state WHERE key IN (?1, ?2, ?3)",
                params![
                    STATE_INCREMENTAL_SCAN,
                    STATE_BACKFILL_CURSOR,
                    STATE_BACKFILL_SYNCED_TOTAL,
                ],
            )?;
            legacy_schema_altered = true;
        }
        if !has_column(&tx, "workshop_items", "visibility_verified_epoch")? {
            tx.execute(
                "ALTER TABLE workshop_items ADD COLUMN visibility_verified_epoch INTEGER",
                [],
            )?;
            added_visibility_epoch = true;
        }
        if has_column(&tx, "workshop_item_revisions", "trust_score")? {
            tx.execute(
                "ALTER TABLE workshop_item_revisions DROP COLUMN trust_score",
                [],
            )?;
            legacy_schema_altered = true;
        }

        if legacy_schema_altered || added_visibility_epoch {
            // Invalidate the completion marker atomically with the schema change so an
            // interrupted backfill always resumes on the next startup.
            tx.execute(
                "DELETE FROM sync_state WHERE key = ?1",
                params![STATE_DATA_MIGRATION_VERSION],
            )?;
        }
        tx.commit()?;
        Ok((legacy_schema_altered, added_visibility_epoch))
    }

    fn run_pending_legacy_column_backfills(
        conn: &mut Connection,
        is_wal: bool,
        announce: bool,
    ) -> anyhow::Result<()> {
        if read_sync_state(conn, STATE_LEGACY_BACKFILL_VISIBILITY_AT)?.is_some() {
            let mut after: Option<i64> = None;
            let mut chunks = 0usize;
            let mut dirty_chunks = 0usize;
            loop {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let (Some(hi), _) = next_workshop_id_upper_bound(&tx, after, MIGRATION_CHUNK_ROWS)?
                else {
                    tx.execute(
                        "DELETE FROM sync_state WHERE key = ?1",
                        params![STATE_LEGACY_BACKFILL_VISIBILITY_AT],
                    )?;
                    tx.commit()?;
                    break;
                };
                let changed = match after {
                    Some(prev) => tx.execute(
                        "UPDATE workshop_items
                         SET visibility_verified_at = last_verified_at
                         WHERE workshop_id > ?1 AND workshop_id <= ?2
                           AND is_listed IS NOT NULL
                           AND visibility_verified_at IS NULL",
                        params![prev, hi],
                    )?,
                    None => tx.execute(
                        "UPDATE workshop_items
                         SET visibility_verified_at = last_verified_at
                         WHERE workshop_id <= ?1
                           AND is_listed IS NOT NULL
                           AND visibility_verified_at IS NULL",
                        params![hi],
                    )?,
                };
                tx.commit()?;
                after = Some(hi);
                chunks += 1;
                if changed > 0 {
                    dirty_chunks += 1;
                }
                if chunks.is_multiple_of(CHECKPOINT_EVERY_CHUNKS) && dirty_chunks > 0 {
                    checkpoint_and_shrink(conn, is_wal);
                    dirty_chunks = 0;
                }
            }
            if dirty_chunks > 0 {
                checkpoint_and_shrink(conn, is_wal);
            }
            if announce {
                tracing::info!("Legacy visibility_verified_at backfill completed");
            }
        }

        if read_sync_state(conn, STATE_LEGACY_BACKFILL_STEAM_VERSION)?.is_some() {
            let mut after: Option<i64> = None;
            let mut chunks = 0usize;
            let mut dirty_chunks = 0usize;
            loop {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let (Some(hi), _) = next_workshop_id_upper_bound(&tx, after, MIGRATION_CHUNK_ROWS)?
                else {
                    tx.execute(
                        "DELETE FROM sync_state WHERE key = ?1",
                        params![STATE_LEGACY_BACKFILL_STEAM_VERSION],
                    )?;
                    tx.commit()?;
                    break;
                };
                let changed = match after {
                    Some(prev) => tx.execute(
                        "UPDATE workshop_items
                         SET steam_version = time_updated
                         WHERE workshop_id > ?1 AND workshop_id <= ?2
                           AND is_admin_override = 0
                           AND source != 'admin_override'
                           AND steam_version IS NULL
                           AND time_updated IS NOT NULL",
                        params![prev, hi],
                    )?,
                    None => tx.execute(
                        "UPDATE workshop_items
                         SET steam_version = time_updated
                         WHERE workshop_id <= ?1
                           AND is_admin_override = 0
                           AND source != 'admin_override'
                           AND steam_version IS NULL
                           AND time_updated IS NOT NULL",
                        params![hi],
                    )?,
                };
                tx.commit()?;
                after = Some(hi);
                chunks += 1;
                if changed > 0 {
                    dirty_chunks += 1;
                }
                if chunks.is_multiple_of(CHECKPOINT_EVERY_CHUNKS) && dirty_chunks > 0 {
                    checkpoint_and_shrink(conn, is_wal);
                    dirty_chunks = 0;
                }
            }
            if dirty_chunks > 0 {
                checkpoint_and_shrink(conn, is_wal);
            }
            if announce {
                tracing::info!("Legacy steam_version backfill completed");
            }
        }

        Ok(())
    }

    fn drop_obsolete_indexes(
        conn: &mut Connection,
        is_wal: bool,
        announce: bool,
    ) -> anyhow::Result<()> {
        let mut dropped_any = false;
        for name in OBSOLETE_INDEXES {
            if !has_index(conn, name)? {
                continue;
            }
            if announce {
                tracing::info!(index = name, "Dropping obsolete catalog SQLite index");
            }
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute(&format!("DROP INDEX IF EXISTS {name}"), [])?;
            tx.commit()?;
            dropped_any = true;
        }
        if dropped_any {
            checkpoint_and_shrink(conn, is_wal);
            crate::purge_allocator_pages();
        }
        Ok(())
    }

    fn fix_admin_override_flags_chunked(conn: &mut Connection, is_wal: bool) -> anyhow::Result<()> {
        let mut after: Option<i64> = None;
        let mut chunks = 0usize;
        let mut dirty_chunks = 0usize;
        loop {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let (Some(hi), _) =
                next_workshop_id_upper_bound(&tx, after, MIGRATION_SCAN_CHUNK_ROWS)?
            else {
                tx.commit()?;
                break;
            };
            let changed = match after {
                Some(prev) => tx.execute(
                    "UPDATE workshop_items
                     SET is_admin_override = 1
                     WHERE workshop_id > ?1 AND workshop_id <= ?2
                       AND source = 'admin_override'
                       AND is_admin_override = 0",
                    params![prev, hi],
                )?,
                None => tx.execute(
                    "UPDATE workshop_items
                     SET is_admin_override = 1
                     WHERE workshop_id <= ?1
                       AND source = 'admin_override'
                       AND is_admin_override = 0",
                    params![hi],
                )?,
            };
            tx.commit()?;
            after = Some(hi);
            chunks += 1;
            if changed > 0 {
                dirty_chunks += 1;
            }
            if chunks.is_multiple_of(CHECKPOINT_EVERY_CHUNKS) && dirty_chunks > 0 {
                checkpoint_and_shrink(conn, is_wal);
                dirty_chunks = 0;
            }
        }
        if dirty_chunks > 0 {
            checkpoint_and_shrink(conn, is_wal);
        }
        Ok(())
    }

    fn scrub_private_details_chunked(
        conn: &mut Connection,
        update_index: bool,
        is_wal: bool,
        announce: bool,
    ) -> anyhow::Result<()> {
        let mut private_ids: Vec<i64> = {
            let mut stmt = conn.prepare(
                "SELECT workshop_id FROM workshop_items WHERE status = 'private_or_unavailable'",
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        if private_ids.is_empty() {
            return Ok(());
        }
        private_ids.sort_unstable();

        let mut scrubbed_total = 0u64;
        let mut dirty_batches = 0usize;
        for (idx, chunk) in private_ids.chunks(MIGRATION_SCRUB_BATCH).enumerate() {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut batch_changed = 0u64;
            for &wid_i64 in chunk {
                if Self::scrub_private_row_tx(&tx, wid_i64, update_index)? {
                    batch_changed += 1;
                }
            }
            tx.commit()?;
            scrubbed_total += batch_changed;
            if batch_changed > 0 {
                dirty_batches += 1;
            }
            if (idx + 1).is_multiple_of(CHECKPOINT_EVERY_CHUNKS) && dirty_batches > 0 {
                checkpoint_and_shrink(conn, is_wal);
                dirty_batches = 0;
            }
        }
        if dirty_batches > 0 {
            checkpoint_and_shrink(conn, is_wal);
        }
        if announce && scrubbed_total > 0 {
            tracing::info!(
                scrubbed_items = scrubbed_total,
                "Scrubbed legacy private Workshop item metadata"
            );
        }
        Ok(())
    }

    fn backfill_visibility_verified_epoch_chunked(
        conn: &mut Connection,
        is_wal: bool,
        announce: bool,
    ) -> anyhow::Result<()> {
        const EPOCH_EXPR: &str = "CASE
            WHEN catalog_indexed = 1
             AND status = 'active'
             AND is_admin_override = 0
             AND (is_listed IS NULL OR is_listed = 1)
            THEN CASE
                WHEN is_listed IS NULL THEN 0
                ELSE COALESCE(unixepoch(COALESCE(visibility_verified_at, last_verified_at)), 0)
            END
            ELSE NULL
        END";

        let first_sql = format!(
            "UPDATE workshop_items
             SET visibility_verified_epoch = {EPOCH_EXPR}
             WHERE workshop_id <= ?1
               AND visibility_verified_epoch IS NOT ({EPOCH_EXPR})"
        );
        let next_sql = format!(
            "UPDATE workshop_items
             SET visibility_verified_epoch = {EPOCH_EXPR}
             WHERE workshop_id > ?1 AND workshop_id <= ?2
               AND visibility_verified_epoch IS NOT ({EPOCH_EXPR})"
        );

        let started = Instant::now();
        let mut after: Option<i64> = None;
        let mut chunks = 0usize;
        let mut dirty_chunks = 0usize;
        let mut scanned_rows = 0u64;
        let mut updated_rows = 0u64;
        let mut next_log_at = LOG_PROGRESS_EVERY_ROWS;

        loop {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let (Some(hi), chunk_count) =
                next_workshop_id_upper_bound(&tx, after, MIGRATION_CHUNK_ROWS)?
            else {
                tx.commit()?;
                break;
            };
            let changed = match after {
                Some(prev) => tx.prepare_cached(&next_sql)?.execute(params![prev, hi])?,
                None => tx.prepare_cached(&first_sql)?.execute(params![hi])?,
            };
            tx.commit()?;

            after = Some(hi);
            chunks += 1;
            scanned_rows += chunk_count;
            updated_rows += changed as u64;
            if changed > 0 {
                dirty_chunks += 1;
            }
            if chunks.is_multiple_of(CHECKPOINT_EVERY_CHUNKS) && dirty_chunks > 0 {
                checkpoint_and_shrink(conn, is_wal);
                dirty_chunks = 0;
            }
            if announce && scanned_rows >= next_log_at {
                tracing::info!(
                    scanned_rows,
                    updated_rows,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "Backfilling visibility_verified_epoch..."
                );
                next_log_at += LOG_PROGRESS_EVERY_ROWS;
            }
        }
        if dirty_chunks > 0 {
            checkpoint_and_shrink(conn, is_wal);
        }
        if announce && updated_rows > 0 {
            tracing::info!(
                updated_rows,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "Finished visibility_verified_epoch backfill"
            );
        }
        Ok(())
    }

    fn ensure_indexes(
        conn: &mut Connection,
        indexes: &[(&str, &str)],
        is_wal: bool,
        announce: bool,
    ) -> anyhow::Result<()> {
        for &(name, ddl) in indexes {
            if has_index(conn, name)? {
                continue;
            }
            let started = Instant::now();
            if announce {
                tracing::info!(index = name, "Creating catalog SQLite index...");
            }
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(ddl)?;
            tx.commit()?;
            checkpoint_and_shrink(conn, is_wal);
            crate::purge_allocator_pages();
            if announce {
                tracing::info!(
                    index = name,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "Created catalog SQLite index"
                );
            }
        }
        Ok(())
    }

    fn search_index_is_current(conn: &Connection) -> anyhow::Result<bool> {
        let current_version = read_sync_state(conn, STATE_SEARCH_INDEX_VERSION)?;
        Ok(current_version.as_deref() == Some(SEARCH_INDEX_VERSION)
            && has_table(conn, "workshop_items_fts")?)
    }

    fn rebuild_search_index_chunked(
        conn: &mut Connection,
        is_wal: bool,
        announce: bool,
    ) -> anyhow::Result<()> {
        let started = Instant::now();
        if announce {
            tracing::info!("Rebuilding catalog FTS5 search index in chunks...");
        }
        {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute(
                "DELETE FROM sync_state WHERE key = ?1",
                params![STATE_SEARCH_INDEX_VERSION],
            )?;
            tx.execute_batch(
                r#"
                DROP TABLE IF EXISTS workshop_items_fts;
                CREATE VIRTUAL TABLE workshop_items_fts USING fts5(
                    title_tokens,
                    title_compact,
                    title_pinyin,
                    creator_tokens,
                    desc_tokens,
                    desc_aliases,
                    tokenize = 'unicode61 remove_diacritics 0'
                );
                "#,
            )?;
            tx.commit()?;
        }
        checkpoint_and_shrink(conn, is_wal);

        let mut after: Option<i64> = None;
        let mut chunks = 0usize;
        let mut indexed_rows = 0u64;
        let mut next_log_at = LOG_PROGRESS_EVERY_ROWS;

        loop {
            let batch: Vec<(i64, String, Option<String>, Option<String>)> = match after {
                Some(prev) => {
                    let mut stmt = conn.prepare_cached(
                        "SELECT workshop_id, title, creator_name, description
                         FROM workshop_items
                         WHERE workshop_id > ?1
                         ORDER BY workshop_id ASC
                         LIMIT ?2",
                    )?;
                    let rows = stmt.query_map(params![prev, MIGRATION_FTS_CHUNK_ROWS], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, Option<String>>(2)?,
                            r.get::<_, Option<String>>(3)?,
                        ))
                    })?;
                    rows.collect::<Result<Vec<_>, _>>()?
                }
                None => {
                    let mut stmt = conn.prepare_cached(
                        "SELECT workshop_id, title, creator_name, description
                         FROM workshop_items
                         ORDER BY workshop_id ASC
                         LIMIT ?1",
                    )?;
                    let rows = stmt.query_map(params![MIGRATION_FTS_CHUNK_ROWS], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, Option<String>>(2)?,
                            r.get::<_, Option<String>>(3)?,
                        ))
                    })?;
                    rows.collect::<Result<Vec<_>, _>>()?
                }
            };

            if batch.is_empty() {
                break;
            }
            let last_wid = batch.last().map(|(wid, _, _, _)| *wid);
            let batch_len = batch.len() as u64;

            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            {
                let mut insert_stmt = tx.prepare_cached(INSERT_SEARCH_DOCUMENT)?;
                for (wid, title, creator_name, description) in batch {
                    let doc = search::build_indexed_document(
                        &title,
                        creator_name.as_deref(),
                        description.as_deref(),
                    );
                    insert_stmt.execute(params![
                        wid,
                        doc.title_tokens,
                        doc.title_compact,
                        doc.title_pinyin,
                        doc.creator_tokens,
                        doc.desc_tokens,
                        doc.desc_aliases,
                    ])?;
                }
            }
            tx.commit()?;

            after = last_wid;
            chunks += 1;
            indexed_rows += batch_len;
            if chunks.is_multiple_of(CHECKPOINT_EVERY_CHUNKS) {
                checkpoint_and_shrink(conn, is_wal);
                crate::purge_allocator_pages();
            }
            if announce && indexed_rows >= next_log_at {
                tracing::info!(
                    indexed_rows,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "Rebuilding catalog FTS5 search index..."
                );
                next_log_at += LOG_PROGRESS_EVERY_ROWS;
            }
        }

        {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute(
                "INSERT INTO sync_state (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![STATE_SEARCH_INDEX_VERSION, SEARCH_INDEX_VERSION],
            )?;
            tx.commit()?;
        }
        checkpoint_and_shrink(conn, is_wal);
        crate::purge_allocator_pages();
        if announce {
            tracing::info!(
                indexed_rows,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "Finished catalog FTS5 search index rebuild"
            );
        }
        Ok(())
    }

    pub(super) fn upsert_search_index_tx(
        tx: &Connection,
        wid: i64,
        title: &str,
        creator_name: Option<&str>,
        description: Option<&str>,
    ) -> anyhow::Result<()> {
        let doc = search::build_indexed_document(title, creator_name, description);
        tx.prepare_cached("DELETE FROM workshop_items_fts WHERE rowid = ?1")?
            .execute(params![wid])?;
        tx.prepare_cached(INSERT_SEARCH_DOCUMENT)?.execute(params![
            wid,
            doc.title_tokens,
            doc.title_compact,
            doc.title_pinyin,
            doc.creator_tokens,
            doc.desc_tokens,
            doc.desc_aliases,
        ])?;
        Ok(())
    }
}
