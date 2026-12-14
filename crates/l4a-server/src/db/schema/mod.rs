mod backfill;
mod ddl;
mod helpers;
#[cfg(test)]
mod tests;

pub(in crate::db) use helpers::{
    check_migration_aborted, checkpoint_and_shrink, has_table, passive_checkpoint,
};

use self::ddl::{
    BASE_TABLES, OBSOLETE_INDEXES, PRE_SCRUB_INDEXES, REQUIRED_INDEXES,
    REQUIRED_WORKSHOP_ITEM_COLUMNS,
};
use self::helpers::{has_column, has_index, is_wal_mode, set_phase, MigrationSyncGuard};
use super::{
    MigrationProgress, ServerRepo, STATE_BACKFILL_CURSOR, STATE_BACKFILL_SYNCED_TOTAL,
    STATE_DATA_MIGRATION_VERSION, STATE_INCREMENTAL_SCAN,
};
use rusqlite::{params, Connection, TransactionBehavior};
use std::time::Instant;

const CURRENT_DATA_MIGRATION_VERSION: &str = "4";
const STATE_LEGACY_BACKFILL_VISIBILITY_AT: &str = "migration_backfill_visibility_verified_at";
const STATE_LEGACY_BACKFILL_STEAM_VERSION: &str = "migration_backfill_steam_version";

pub(in crate::db) const PASSIVE_CHECKPOINT_EVERY_CHUNKS: usize = 32;
pub(in crate::db) const LOG_PROGRESS_EVERY_ROWS: u64 = 20_000;

impl ServerRepo {
    pub(in crate::db) fn migrate_with_progress(
        &self,
        progress: Option<&MigrationProgress>,
    ) -> anyhow::Result<()> {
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
        set_phase(progress, "正在检查 SQLite 表结构与回收旧会话 WAL 日志…");

        // Reclaim any oversized leftover WAL from a previously interrupted upgrade attempt first.
        checkpoint_and_shrink(&writer, is_wal);

        let mut guard = MigrationSyncGuard::enter(&mut writer, is_wal, announce)?;
        Self::create_base_tables(guard.conn_mut())?;

        let (legacy_schema_altered, added_visibility_epoch) =
            Self::migrate_columns(guard.conn_mut())?;
        Self::run_pending_legacy_column_backfills(guard.conn_mut(), is_wal, announce, progress)?;
        Self::drop_obsolete_indexes(guard.conn_mut(), is_wal, announce, progress)?;

        let index_current = Self::search_index_is_current(guard.conn_mut())?;
        let data_mig_version =
            Self::get_sync_state_with_conn(guard.conn_mut(), STATE_DATA_MIGRATION_VERSION)?;
        // Databases already at v3/v4 have completed private-metadata scrubbing, admin-override flag
        // normalization, and `visibility_verified_epoch` backfill unless a v2 rollback invalidated it.
        let row_backfill_needed = !matches!(data_mig_version.as_deref(), Some("3" | "4"))
            || legacy_schema_altered
            || added_visibility_epoch;
        let data_migration_needed = data_mig_version.as_deref()
            != Some(CURRENT_DATA_MIGRATION_VERSION)
            || row_backfill_needed
            || !index_current;

        if row_backfill_needed {
            Self::ensure_indexes(
                guard.conn_mut(),
                &PRE_SCRUB_INDEXES,
                is_wal,
                announce,
                progress,
            )?;
            Self::scrub_private_details_chunked(guard.conn_mut(), is_wal, announce, progress)?;
            Self::backfill_override_and_visibility_epoch_chunked(
                guard.conn_mut(),
                is_wal,
                announce,
                progress,
            )?;
        }

        Self::ensure_indexes(
            guard.conn_mut(),
            &REQUIRED_INDEXES,
            is_wal,
            announce,
            progress,
        )?;

        Self::ensure_search_index_chunked(
            guard.conn_mut(),
            data_migration_needed,
            is_wal,
            announce,
            progress,
        )?;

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
        if Self::get_sync_state_with_conn(conn, STATE_LEGACY_BACKFILL_VISIBILITY_AT)?.is_some()
            || Self::get_sync_state_with_conn(conn, STATE_LEGACY_BACKFILL_STEAM_VERSION)?.is_some()
        {
            return Ok(false);
        }
        if Self::get_sync_state_with_conn(conn, STATE_DATA_MIGRATION_VERSION)?.as_deref()
            != Some(CURRENT_DATA_MIGRATION_VERSION)
        {
            return Ok(false);
        }
        if Self::search_index_rebuild_pending(conn)? || !Self::search_index_is_current(conn)? {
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
}
