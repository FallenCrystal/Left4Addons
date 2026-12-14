use super::ddl::{REQUIRED_WORKSHOP_ITEM_COLUMNS, V2_STATUS_INDEX};
use super::helpers::has_index;
use crate::db::ServerRepo;
use l4a_protocol::{SearchQuery, WorkshopId};
use rusqlite::{params, Connection};

fn q_val<T: rusqlite::types::FromSql>(conn: &Connection, sql: &str) -> T {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn reupgrade_backfills_visibility_after_v2_writes_even_if_index_removal_was_committed() {
    for interrupted in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog.db");
        drop(ServerRepo::open(&path).unwrap());

        let mut legacy = Connection::open(&path).unwrap();
        legacy
            .execute_batch(
                "CREATE INDEX idx_workshop_items_status_updated ON workshop_items(status, time_updated DESC);
                 INSERT INTO workshop_items
                     (workshop_id, file_type, status, title, source, fetched_at, last_verified_at, catalog_indexed, is_listed)
                 VALUES (1, 'item', 'active', 'Listed map', 'steam_kit', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1, 1),
                        (2, 'item', 'active', 'Unlisted map', 'steam_kit', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1, 0);
                 UPDATE workshop_items SET visibility_verified_epoch = 0 WHERE workshop_id = 2;",
            )
            .unwrap();
        ServerRepo::upsert_search_index_tx(&legacy, 1, "Listed map", None, None).unwrap();
        ServerRepo::upsert_search_index_tx(&legacy, 2, "Unlisted map", None, None).unwrap();

        if interrupted {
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

    {
        let mut conn = Connection::open(&db_path).unwrap();
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = OFF;")
            .unwrap();
        ServerRepo::create_base_tables(&mut conn).unwrap();
        conn.execute_batch(
            "ALTER TABLE workshop_items DROP COLUMN visibility_verified_epoch;
             CREATE INDEX idx_workshop_items_catalog_public ON workshop_items(catalog_indexed, is_listed);
             CREATE VIRTUAL TABLE workshop_items_fts USING fts5(
                 title_tokens, title_compact, title_pinyin, creator_tokens, desc_tokens, desc_aliases,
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
            for (id, status, title, desc, author, src, vis_at, listed, indexed) in [
                (
                    3001i64,
                    "active",
                    "Null Listed",
                    None,
                    None,
                    "steam_kit",
                    None,
                    None::<i64>,
                    1i64,
                ),
                (
                    3002,
                    "item",
                    "Cache Only",
                    None,
                    None,
                    "steam_kit",
                    Some("2026-11-28T00:00:00Z"),
                    Some(1),
                    0,
                ),
                (
                    3003,
                    "active",
                    "Admin Legacy",
                    None,
                    None,
                    "admin_override",
                    Some("2026-11-28T00:00:00Z"),
                    Some(1),
                    1,
                ),
                (
                    3004,
                    "private_or_unavailable",
                    "Secret Private Title",
                    Some("Secret Private Description"),
                    Some("Secret Author"),
                    "steam_kit",
                    Some("2026-11-28T00:00:00Z"),
                    Some(0),
                    0,
                ),
            ] {
                stmt.execute(params![
                    id, status, title, desc, author, src, vis_at, listed, indexed, 0i64
                ])
                .unwrap();
            }
        }
        tx.execute(
            "INSERT INTO workshop_item_dependencies (parent_workshop_id, dep_workshop_id, dep_title, updated_at)
             VALUES (1, 3004, 'Secret Dep Title', '2026-11-28T00:00:00Z'),
                    (3004, 2, 'Outgoing Secret Dep', '2026-11-28T00:00:00Z')",
            [],
        )
        .unwrap();
        tx.commit().unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
    }

    let repo = ServerRepo::open(&db_path).unwrap();
    {
        let conn = repo.lock_reader().unwrap();
        assert_eq!(
            q_val::<i64>(&conn, "SELECT COUNT(*) FROM workshop_items WHERE workshop_id BETWEEN 1 AND 2400 AND visibility_verified_epoch = unixepoch('2026-11-28T00:00:00Z')"),
            2400
        );
        assert_eq!(
            q_val::<Option<i64>>(
                &conn,
                "SELECT visibility_verified_epoch FROM workshop_items WHERE workshop_id = 3001"
            ),
            Some(0)
        );
        assert_eq!(
            q_val::<Option<i64>>(
                &conn,
                "SELECT visibility_verified_epoch FROM workshop_items WHERE workshop_id = 3002"
            ),
            None
        );
        let (override_flag, override_epoch): (i64, Option<i64>) = conn
            .query_row("SELECT is_admin_override, visibility_verified_epoch FROM workshop_items WHERE workshop_id = 3003", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((override_flag, override_epoch), (1, None));
        let (priv_title, priv_desc): (String, Option<String>) = conn
            .query_row(
                "SELECT title, description FROM workshop_items WHERE workshop_id = 3004",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((priv_title.as_str(), priv_desc), ("Workshop #3004", None));
        assert_eq!(q_val::<Option<String>>(&conn, "SELECT dep_title FROM workshop_item_dependencies WHERE parent_workshop_id = 1 AND dep_workshop_id = 3004"), None);
        assert_eq!(
            q_val::<i64>(
                &conn,
                "SELECT COUNT(*) FROM workshop_item_dependencies WHERE parent_workshop_id = 3004"
            ),
            0
        );
        assert!(!has_index(&conn, "idx_workshop_items_catalog_public").unwrap());
        assert!(has_index(&conn, "idx_workshop_items_listing_recheck_v1").unwrap());
    }
    drop(repo);

    let wal_len = std::fs::metadata(format!("{}-wal", db_path.display()))
        .map(|m| m.len())
        .unwrap_or(0);
    assert_eq!(wal_len, 0, "migration must leave WAL truncated");

    Connection::open(&db_path)
        .unwrap()
        .execute_batch(
            "UPDATE workshop_items SET visibility_verified_epoch = NULL WHERE workshop_id > 1200;
             DELETE FROM sync_state WHERE key IN ('data_migration_version', 'search_index_version');
             DROP INDEX idx_workshop_items_listing_recheck_v1;",
        )
        .unwrap();

    let resumed = ServerRepo::open(&db_path).unwrap();
    {
        let conn = resumed.lock_reader().unwrap();
        assert_eq!(
            q_val::<i64>(&conn, "SELECT COUNT(*) FROM workshop_items WHERE workshop_id BETWEEN 1 AND 2400 AND visibility_verified_epoch = unixepoch('2026-11-28T00:00:00Z')"),
            2400
        );
        assert!(has_index(&conn, "idx_workshop_items_listing_recheck_v1").unwrap());
    }
    for (q, id) in [("Chunked Map 1", 1), ("Chunked Map 2400", 2400)] {
        let hit = resumed
            .search(
                &SearchQuery {
                    query: Some(q.into()),
                    page: 1,
                    page_size: 10,
                    ..Default::default()
                },
                true,
            )
            .unwrap();
        assert!(hit.items.iter().any(|i| i.workshop_id == WorkshopId(id)));
    }
    drop(resumed);

    let fast = ServerRepo::open(&db_path).unwrap();
    assert_eq!(fast.total_items_count().unwrap(), 2404);
}

#[test]
fn legacy_pre_v2_column_backfills_chunk_and_clear_pending_markers() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("pre_v2.db");
    {
        let mut conn = Connection::open(&db_path).unwrap();
        ServerRepo::create_base_tables(&mut conn).unwrap();
        for col in REQUIRED_WORKSHOP_ITEM_COLUMNS {
            conn.execute(&format!("ALTER TABLE workshop_items DROP COLUMN {col}"), [])
                .unwrap();
        }
        conn.execute_batch(
            "DROP TABLE workshop_item_dependencies;
             DROP TABLE workshop_item_revisions;
             DROP TABLE audit_log;
             DROP TABLE sync_state;
             INSERT INTO workshop_items (workshop_id, file_type, status, title, time_updated, source, fetched_at, last_verified_at)
             VALUES (10, 'item', 'active', 'Normal Legacy', 1700000100, 'steam_kit', '2026-11-28T00:00:00Z', '2026-11-28T00:00:00Z'),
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
    assert_eq!(
        (normal_steam_ver, normal_override),
        (Some(1_700_000_100), 0)
    );

    let (admin_steam_ver, admin_listed, admin_indexed, admin_vis_at): (Option<i64>, Option<i64>, i64, Option<String>) = conn
        .query_row(
            "SELECT steam_version, is_listed, catalog_indexed, visibility_verified_at FROM workshop_items WHERE workshop_id = 11",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(admin_steam_ver, None);
    assert_eq!(admin_listed, Some(1));
    assert_eq!(admin_indexed, 1);
    assert_eq!(admin_vis_at.as_deref(), Some("2026-11-28T00:00:00Z"));
    assert_eq!(
        q_val::<i64>(&conn, "SELECT COUNT(*) FROM sync_state WHERE key IN ('migration_backfill_visibility_verified_at', 'migration_backfill_steam_version')"),
        0
    );
}
