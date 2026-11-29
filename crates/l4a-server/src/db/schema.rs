use super::{
    has_column, has_table, ServerRepo, INSERT_SEARCH_DOCUMENT, STATE_BACKFILL_CURSOR,
    STATE_BACKFILL_SYNCED_TOTAL, STATE_DATA_MIGRATION_VERSION, STATE_INCREMENTAL_SCAN,
    STATE_SEARCH_INDEX_VERSION,
};
use crate::search::{self, SEARCH_INDEX_VERSION};
use rusqlite::{params, Connection, OptionalExtension, Transaction};

const CURRENT_DATA_MIGRATION_VERSION: &str = "3";

impl ServerRepo {
    pub(super) fn migrate(&self) -> anyhow::Result<()> {
        self.with_transaction(Self::migrate_tx)?;
        if let Ok(writer) = self.writer.lock() {
            let _ = writer.execute_batch("PRAGMA shrink_memory;");
        }
        Ok(())
    }

    fn migrate_tx(conn: &Transaction<'_>) -> anyhow::Result<()> {
        conn.execute_batch(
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
            CREATE INDEX IF NOT EXISTS idx_workshop_items_file_type ON workshop_items(file_type);
            CREATE INDEX IF NOT EXISTS idx_workshop_items_subscriptions ON workshop_items(subscriptions DESC);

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

            CREATE INDEX IF NOT EXISTS idx_dependencies_child ON workshop_item_dependencies(dep_workshop_id);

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
            CREATE INDEX IF NOT EXISTS idx_revisions_wid ON workshop_item_revisions(workshop_id, id DESC);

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
            CREATE INDEX IF NOT EXISTS idx_audit_log_created ON audit_log(id DESC);

            CREATE TABLE IF NOT EXISTS sync_state (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            "#,
        )?;

        let mut legacy_schema_altered = false;
        let mut needs_recheck_epoch_backfill = false;

        if !has_column(conn, "workshop_items", "previews_json")? {
            conn.execute(
                "ALTER TABLE workshop_items ADD COLUMN previews_json TEXT NOT NULL DEFAULT '[]'",
                [],
            )?;
            legacy_schema_altered = true;
        }
        if !has_column(conn, "workshop_items", "is_admin_override")? {
            conn.execute(
                "ALTER TABLE workshop_items ADD COLUMN is_admin_override INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
            legacy_schema_altered = true;
            needs_recheck_epoch_backfill = true;
        }
        if !has_column(conn, "workshop_items", "is_listed")? {
            conn.execute(
                "ALTER TABLE workshop_items ADD COLUMN is_listed INTEGER",
                [],
            )?;
            conn.execute(
                "UPDATE workshop_items SET is_listed = 1 WHERE is_admin_override = 1 OR source = 'admin_override'",
                [],
            )?;
            legacy_schema_altered = true;
            needs_recheck_epoch_backfill = true;
        }
        if !has_column(conn, "workshop_items", "visibility_verified_at")? {
            conn.execute(
                "ALTER TABLE workshop_items ADD COLUMN visibility_verified_at TEXT",
                [],
            )?;
            conn.execute(
                "UPDATE workshop_items SET visibility_verified_at = last_verified_at WHERE is_listed IS NOT NULL",
                [],
            )?;
            legacy_schema_altered = true;
            needs_recheck_epoch_backfill = true;
        }
        if !has_column(conn, "workshop_items", "steam_version")? {
            conn.execute(
                "ALTER TABLE workshop_items ADD COLUMN steam_version INTEGER",
                [],
            )?;
            conn.execute(
                "UPDATE workshop_items SET steam_version = time_updated
                 WHERE is_admin_override = 0 AND source != 'admin_override'",
                [],
            )?;
            legacy_schema_altered = true;
        }
        if !has_column(conn, "workshop_items", "consumer_appid")? {
            conn.execute(
                "ALTER TABLE workshop_items ADD COLUMN consumer_appid INTEGER",
                [],
            )?;
        }
        if !has_column(conn, "workshop_items", "catalog_indexed")? {
            conn.execute(
                "ALTER TABLE workshop_items ADD COLUMN catalog_indexed INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
            // The legacy cache recorded no per-item catalog provenance beyond admin overrides.
            conn.execute(
                "UPDATE workshop_items SET catalog_indexed = 1 WHERE is_admin_override = 1 OR source = 'admin_override'",
                [],
            )?;
            conn.execute(
                "DELETE FROM sync_state WHERE key IN (?1, ?2, ?3)",
                params![
                    STATE_INCREMENTAL_SCAN,
                    STATE_BACKFILL_CURSOR,
                    STATE_BACKFILL_SYNCED_TOTAL,
                ],
            )?;
            legacy_schema_altered = true;
            needs_recheck_epoch_backfill = true;
        }
        if !has_column(conn, "workshop_items", "visibility_verified_epoch")? {
            conn.execute(
                "ALTER TABLE workshop_items ADD COLUMN visibility_verified_epoch INTEGER",
                [],
            )?;
            needs_recheck_epoch_backfill = true;
        }
        if has_column(conn, "workshop_item_revisions", "trust_score")? {
            conn.execute(
                "ALTER TABLE workshop_item_revisions DROP COLUMN trust_score",
                [],
            )?;
            legacy_schema_altered = true;
        }

        let index_current = Self::search_index_is_current(conn)?;
        let data_mig_version: Option<String> = conn
            .query_row(
                "SELECT value FROM sync_state WHERE key = ?1",
                params![STATE_DATA_MIGRATION_VERSION],
                |r| r.get(0),
            )
            .optional()?;
        let data_migration_needed = data_mig_version.as_deref()
            != Some(CURRENT_DATA_MIGRATION_VERSION)
            || legacy_schema_altered
            || !index_current;

        if data_migration_needed {
            conn.execute(
                "UPDATE workshop_items SET is_admin_override = 1
                 WHERE source = 'admin_override' AND is_admin_override = 0",
                [],
            )?;
            // Older CM builds may have cached account-visible details as full private rows.
            Self::scrub_private_details_tx(conn, None, index_current)?;
            needs_recheck_epoch_backfill = true;
        }

        if needs_recheck_epoch_backfill {
            conn.execute(
                "UPDATE workshop_items
                 SET visibility_verified_epoch = CASE
                     WHEN catalog_indexed = 1
                      AND status = 'active'
                      AND is_admin_override = 0
                      AND (is_listed IS NULL OR is_listed = 1)
                     THEN CASE
                         WHEN is_listed IS NULL THEN 0
                         ELSE COALESCE(unixepoch(COALESCE(visibility_verified_at, last_verified_at)), 0)
                     END
                     ELSE NULL
                 END",
                [],
            )?;
        }

        conn.execute_batch(
            r#"
            DROP INDEX IF EXISTS idx_workshop_items_catalog_public;
            DROP INDEX IF EXISTS idx_workshop_items_status_updated;
            DROP INDEX IF EXISTS idx_workshop_items_listed_updated_v1;
            DROP INDEX IF EXISTS idx_workshop_items_listed_newest_v1;
            CREATE INDEX IF NOT EXISTS idx_workshop_items_status_updated_v2
                ON workshop_items(status, COALESCE(time_updated, 0) DESC, workshop_id DESC);
            CREATE INDEX IF NOT EXISTS idx_workshop_items_admin_updated_v1
                ON workshop_items(COALESCE(time_updated, 0) DESC, workshop_id DESC);
            CREATE INDEX IF NOT EXISTS idx_workshop_items_status_ftype_v1
                ON workshop_items(status, file_type);
            CREATE INDEX IF NOT EXISTS idx_workshop_items_listed_updated_v2
                ON workshop_items(
                    file_type,
                    COALESCE(time_updated, 0) DESC,
                    workshop_id DESC
                ) WHERE catalog_indexed = 1 AND is_listed = 1;
            CREATE INDEX IF NOT EXISTS idx_workshop_items_listed_newest_v2
                ON workshop_items(
                    file_type,
                    COALESCE(time_created, 0) DESC,
                    workshop_id DESC
                ) WHERE catalog_indexed = 1 AND is_listed = 1;
            CREATE INDEX IF NOT EXISTS idx_workshop_items_listing_recheck_v1
                ON workshop_items(visibility_verified_epoch ASC, workshop_id ASC)
                WHERE visibility_verified_epoch IS NOT NULL;
            CREATE INDEX IF NOT EXISTS idx_workshop_items_catalog_public_v2
                ON workshop_items(
                    catalog_indexed,
                    is_listed,
                    file_type,
                    COALESCE(subscriptions, 0) DESC,
                    workshop_id ASC
                );
            CREATE INDEX IF NOT EXISTS idx_workshop_items_catalog_relevance_v1
                ON workshop_items(
                    catalog_indexed,
                    is_listed,
                    file_type,
                    COALESCE(subscriptions, 0) DESC,
                    COALESCE(time_updated, 0) DESC,
                    workshop_id ASC
                );
            "#,
        )?;

        if !index_current {
            Self::rebuild_search_index_tx(conn)?;
        }
        if data_migration_needed {
            conn.execute(
                "INSERT INTO sync_state (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![STATE_DATA_MIGRATION_VERSION, CURRENT_DATA_MIGRATION_VERSION],
            )?;
        }
        Ok(())
    }

    fn search_index_is_current(tx: &Transaction<'_>) -> anyhow::Result<bool> {
        let current_version: Option<String> = tx
            .query_row(
                "SELECT value FROM sync_state WHERE key = ?1",
                params![STATE_SEARCH_INDEX_VERSION],
                |r| r.get(0),
            )
            .optional()?;
        Ok(current_version.as_deref() == Some(SEARCH_INDEX_VERSION)
            && has_table(tx, "workshop_items_fts")?)
    }

    fn rebuild_search_index_tx(tx: &Transaction<'_>) -> anyhow::Result<()> {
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

        let mut select_stmt =
            tx.prepare("SELECT workshop_id, title, creator_name, description FROM workshop_items")?;
        let rows = select_stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?;
        let mut insert_stmt = tx.prepare(INSERT_SEARCH_DOCUMENT)?;
        for row in rows {
            let (wid, title, creator_name, description) = row?;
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
        drop(insert_stmt);
        drop(select_stmt);

        tx.execute(
            "INSERT INTO sync_state (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![STATE_SEARCH_INDEX_VERSION, SEARCH_INDEX_VERSION],
        )?;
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
