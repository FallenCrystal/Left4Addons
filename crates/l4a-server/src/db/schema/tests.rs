use super::ddl::V2_STATUS_INDEX;
use super::helpers::has_index;
use crate::db::ServerRepo;
use l4a_protocol::WorkshopId;
use rusqlite::{params, Connection};

#[test]
fn reupgrade_backfills_visibility_after_v2_writes_even_if_index_removal_was_committed() {
    for interrupted in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog.db");
        drop(ServerRepo::open(&path).unwrap());

        let mut legacy = Connection::open(&path).unwrap();
        legacy
            .execute_batch(
                "CREATE INDEX idx_workshop_items_status_updated
                 ON workshop_items(status, time_updated DESC);
             INSERT INTO workshop_items
                 (workshop_id, file_type, status, title, source, fetched_at, last_verified_at,
                  catalog_indexed, is_listed)
             VALUES (1, 'item', 'active', 'Listed map', 'steam_kit',
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1, 1),
                    (2, 'item', 'active', 'Unlisted map', 'steam_kit',
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1, 0);
             UPDATE workshop_items SET visibility_verified_epoch = 0 WHERE workshop_id = 2;",
            )
            .unwrap();
        ServerRepo::upsert_search_index_tx(&legacy, 1, "Listed map", None, None).unwrap();
        ServerRepo::upsert_search_index_tx(&legacy, 2, "Unlisted map", None, None).unwrap();

        if interrupted {
            // Simulate a stop after the obsolete index was removed and before the backfill.
            ServerRepo::drop_obsolete_indexes(&mut legacy, true, false, None).unwrap();
            assert!(!has_index(&legacy, V2_STATUS_INDEX).unwrap());
        }
        drop(legacy);

        let repo = ServerRepo::open(&path).unwrap();
        let cutoff = 1_767_225_600;
        assert_eq!(
            repo.listing_recheck_ids(None, cutoff, 100).unwrap(),
            vec![(cutoff, WorkshopId(1))]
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
