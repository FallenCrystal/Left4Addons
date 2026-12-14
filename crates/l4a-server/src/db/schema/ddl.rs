use super::helpers::{check_migration_aborted, checkpoint_and_shrink, has_index, set_phase};
use crate::db::{MigrationProgress, ServerRepo};
use rusqlite::{Connection, TransactionBehavior};
use std::time::Instant;

pub(super) const V2_STATUS_INDEX: &str = "idx_workshop_items_status_updated";

pub(super) const BASE_TABLES: [&str; 5] = [
    "workshop_items",
    "workshop_item_dependencies",
    "workshop_item_revisions",
    "audit_log",
    "sync_state",
];

pub(super) const REQUIRED_WORKSHOP_ITEM_COLUMNS: [&str; 8] = [
    "previews_json",
    "is_admin_override",
    "is_listed",
    "visibility_verified_at",
    "steam_version",
    "consumer_appid",
    "catalog_indexed",
    "visibility_verified_epoch",
];

pub(super) const OBSOLETE_INDEXES: [&str; 6] = [
    "idx_workshop_items_catalog_public",
    V2_STATUS_INDEX,
    "idx_workshop_items_listed_updated_v1",
    "idx_workshop_items_listed_newest_v1",
    "idx_workshop_items_status_ftype_v1",
    "idx_workshop_items_subscriptions",
];

pub(super) const PRE_SCRUB_INDEXES: [(&str, &str); 2] = [
    (
        "idx_dependencies_child",
        "CREATE INDEX IF NOT EXISTS idx_dependencies_child
             ON workshop_item_dependencies(dep_workshop_id)",
    ),
    (
        "idx_workshop_items_counts_v1",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_counts_v1
             ON workshop_items(status, file_type, catalog_indexed, is_listed)",
    ),
];

pub(super) const REQUIRED_INDEXES: [(&str, &str); 14] = [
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
        "idx_workshop_items_counts_v1",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_counts_v1
             ON workshop_items(status, file_type, catalog_indexed, is_listed)",
    ),
    (
        "idx_workshop_items_admin_override_v1",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_admin_override_v1
             ON workshop_items(workshop_id) WHERE is_admin_override = 1",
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
        "idx_workshop_items_admin_subs_v1",
        "CREATE INDEX IF NOT EXISTS idx_workshop_items_admin_subs_v1
             ON workshop_items(COALESCE(subscriptions, 0) DESC, workshop_id ASC)",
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

impl ServerRepo {
    pub(super) fn create_base_tables(conn: &mut Connection) -> anyhow::Result<()> {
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

    pub(super) fn ensure_indexes(
        conn: &mut Connection,
        indexes: &[(&str, &str)],
        is_wal: bool,
        announce: bool,
        progress: Option<&MigrationProgress>,
    ) -> anyhow::Result<()> {
        for &(name, ddl) in indexes {
            check_migration_aborted(progress)?;
            if has_index(conn, name)? {
                continue;
            }
            set_phase(progress, format!("正在构建 SQLite 索引 ({name})…"));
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
}
