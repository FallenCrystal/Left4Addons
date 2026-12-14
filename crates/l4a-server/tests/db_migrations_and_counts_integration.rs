mod common;

use axum::http::StatusCode;
use chrono::{Duration, Utc};
use common::{
    admin_status, catalog_default_state, encode_q, found_obs, item, item_with, json_request,
    private_obs, sample_item,
    search::{insert_query_items, search_result_ids},
    seed_items,
};
use l4a_protocol::{
    MetadataSource, SearchQuery, WorkshopDependency, WorkshopFileType, WorkshopId,
    WorkshopItemRecord, WorkshopItemStatus,
};
use l4a_server::{
    build_router,
    config::{CatalogConfig, CatalogConfigStore},
    db::ServerRepo,
    upstream::{MockWorkshopUpstream, QUERY_TYPE_RANKED_BY_PUBLICATION_DATE},
    ServerState,
};
use serde_json::json;
use std::sync::Arc;

fn explain_plan(conn: &rusqlite::Connection, sql: &str) -> String {
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    stmt.query_map([], |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect::<Vec<_>>()
        .join(" | ")
}

#[test]
fn upgrades_legacy_revisions_and_locks_existing_admin_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.db");
    {
        let repo = ServerRepo::open(&path).unwrap();
        let override_item = item_with(8001, "Legacy override", |i| {
            i.time_updated = Some(2_000);
            i.description = Some("LegacyDayBreak".into());
            i.source = MetadataSource::AdminOverride;
        });
        repo.upsert_item(&override_item, true, true).unwrap();
        let private = item_with(8003, "Account only", |i| {
            i.file_url = Some("https://example.test/private".into());
            i.status = WorkshopItemStatus::PrivateOrUnavailable;
        });
        repo.upsert_item(&private, false, true).unwrap();
    }

    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "DROP INDEX idx_revisions_wid;
         ALTER TABLE workshop_item_revisions RENAME TO revision_fixture;
         CREATE TABLE workshop_item_revisions (
             id INTEGER PRIMARY KEY AUTOINCREMENT, workshop_id INTEGER NOT NULL,
             status TEXT NOT NULL, title TEXT NOT NULL, time_updated INTEGER,
             dependencies_json TEXT NOT NULL, source TEXT NOT NULL,
             trust_score INTEGER NOT NULL, recorded_at TEXT NOT NULL
         );
         INSERT INTO workshop_item_revisions
             SELECT id, workshop_id, status, title, time_updated, dependencies_json, source, 60, recorded_at
             FROM revision_fixture;
         DROP TABLE revision_fixture;
         CREATE INDEX idx_revisions_wid ON workshop_item_revisions(workshop_id, id DESC);
         DROP INDEX IF EXISTS idx_workshop_items_admin_override_v1;
         ALTER TABLE workshop_items DROP COLUMN is_admin_override;
         ALTER TABLE workshop_items DROP COLUMN steam_version;
         ALTER TABLE workshop_items DROP COLUMN previews_json;
         DROP TABLE workshop_items_fts;
         CREATE VIRTUAL TABLE workshop_items_fts USING fts5(
             title_tokens, title_compact, title_pinyin, creator_tokens, desc_tokens
         );
         INSERT INTO workshop_items_fts (rowid, title_tokens, desc_tokens)
         VALUES (8001, 'legacy override', 'legacy day break'), (8003, 'account only', '');
         UPDATE sync_state SET value = '1' WHERE key = 'search_index_version';",
    )
    .unwrap();
    drop(conn);

    let repo = ServerRepo::open(&path).unwrap();
    let outcome = |id| found_obs(sample_item(id, "Steam update", 200, None));
    let summary = repo
        .apply_upstream_outcomes(&[outcome(8001), outcome(8002)])
        .unwrap();
    assert_eq!((summary.skipped_overrides, summary.active_upserted), (1, 1));

    let stored = repo.get_item(WorkshopId(8001)).unwrap().unwrap();
    assert!(stored.is_admin_override && stored.record.title == "Legacy override");
    let historical = repo.list_revisions(WorkshopId(8001)).unwrap();
    assert_eq!(
        (historical.len(), historical[0].title.as_str()),
        (1, "Legacy override")
    );
    let private = repo.get_item(WorkshopId(8003)).unwrap().unwrap().record;
    assert_eq!(
        (private.status, private.title.as_str()),
        (WorkshopItemStatus::PrivateOrUnavailable, "Workshop #8003")
    );
    assert!(private.file_url.is_none());
    for (q, expected) in [("legacydaybreak", 1), ("account only", 0)] {
        assert_eq!(
            repo.search(
                &SearchQuery {
                    query: Some(q.into()),
                    ..Default::default()
                },
                false
            )
            .unwrap()
            .total,
            expected,
            "{q}"
        );
    }
    let written = repo.list_revisions(WorkshopId(8002)).unwrap();
    assert_eq!(written.len(), 1);
    assert!(written[0].id > historical[0].id);

    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE IF EXISTS workshop_items_fts; DELETE FROM sync_state WHERE key = 'search_index_version';")
        .unwrap();

    let rebuilt = ServerRepo::open(&path).unwrap();
    let res = rebuilt
        .search(
            &SearchQuery {
                query: Some("LegacyOverride".into()),
                ..Default::default()
            },
            false,
        )
        .unwrap();
    assert_eq!((res.total, res.items[0].workshop_id), (1, WorkshopId(8001)));

    assert!(rebuilt
        .clear_admin_override(WorkshopId(8001), "test")
        .unwrap());
    assert_eq!(
        rebuilt
            .apply_upstream_outcomes(&[outcome(8001)])
            .unwrap()
            .active_upserted,
        1
    );
    let rec = rebuilt.get_item(WorkshopId(8001)).unwrap().unwrap().record;
    assert_eq!(
        (rec.time_updated, rec.title.as_str()),
        (Some(200), "Steam update")
    );
}

#[test]
fn upstream_refresh_reindexes_only_changed_effective_search_fields() {
    let repo = ServerRepo::open_in_memory().unwrap();
    let mut item = item_with(8501, "Original map", |i| {
        i.description = Some("DayBreak".into())
    });
    repo.upsert_item(&item, false, true).unwrap();

    repo.with_transaction(|tx| {
        tx.execute_batch(
            "CREATE TEMP TRIGGER fail_search_delete BEFORE DELETE ON workshop_items_fts_content
              BEGIN SELECT RAISE(ABORT, 'unexpected search index delete'); END;
             CREATE TEMP TRIGGER fail_search_insert BEFORE INSERT ON workshop_items_fts_content
              BEGIN SELECT RAISE(ABORT, 'unexpected search index insert'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    let refresh = |item: &WorkshopItemRecord| {
        assert_eq!(
            repo.apply_upstream_outcomes(&[found_obs(item.clone())])
                .unwrap()
                .active_upserted,
            1
        );
    };
    item.fetched_at += chrono::TimeDelta::seconds(1);
    refresh(&item);
    item.creator_name = None;
    item.description = None;
    item.fetched_at += chrono::TimeDelta::seconds(1);
    refresh(&item);
    let stored = repo.get_item(item.workshop_id).unwrap().unwrap();
    assert_eq!(stored.last_verified_at, item.fetched_at);
    assert_eq!(
        (
            stored.record.creator_name.as_deref(),
            stored.record.description.as_deref()
        ),
        (Some("Mapper"), Some("DayBreak"))
    );

    repo.with_transaction(|tx| {
        Ok(tx.execute_batch("DROP TRIGGER fail_search_delete; DROP TRIGGER fail_search_insert;")?)
    })
    .unwrap();
    let total = |q: &str| {
        repo.search(
            &SearchQuery {
                query: Some(q.into()),
                ..Default::default()
            },
            false,
        )
        .unwrap()
        .total
    };

    item.creator_name = Some("OtherAuthor".into());
    item.fetched_at += chrono::TimeDelta::seconds(1);
    refresh(&item);
    assert_eq!(
        (total("otherauthor"), total("mapper"), total("daybreak")),
        (1, 0, 1)
    );

    item.creator_name = None;
    item.description = Some("EarlyDays".into());
    item.fetched_at += chrono::TimeDelta::seconds(1);
    refresh(&item);
    assert_eq!(
        (total("earlydays"), total("daybreak"), total("otherauthor")),
        (1, 0, 1)
    );

    item.title = "Renamed map".into();
    item.fetched_at += chrono::TimeDelta::seconds(1);
    refresh(&item);
    assert_eq!((total("renamed"), total("original")), (1, 0));
}

#[tokio::test]
async fn private_tombstones_are_scrubbed_on_upgrade_and_unlock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    {
        let repo = ServerRepo::open(&path).unwrap();
        repo.with_transaction(|tx| {
            tx.execute_batch(
                "UPDATE sync_state SET value = '2' WHERE key = 'data_migration_version';
                 INSERT INTO workshop_items (
                     workshop_id, file_type, status, title, source, fetched_at, last_verified_at,
                     creator_steam_id, file_size, time_created, time_updated, subscriptions, favorites
                 ) VALUES (
                     8221, 'item', 'private_or_unavailable', 'Workshop #8221', 'steam_kit',
                     '2024-01-01T00:00:00Z', '2024-01-01T00:00:00Z', '123', 77, 100, 200, 3, 4
                 );",
            )?;
            Ok(())
        })
        .unwrap();
    }

    let repo = Arc::new(ServerRepo::open(&path).unwrap());
    let locked = item_with(8222, "Hidden override", |i| {
        i.time_updated = Some(300);
        i.file_url = Some("https://example.test/item".into());
        i.status = WorkshopItemStatus::PrivateOrUnavailable;
        i.source = MetadataSource::AdminOverride;
        i.dependencies.push(WorkshopDependency {
            workshop_id: WorkshopId(8223),
            title: Some("Hidden dependency".into()),
            required: true,
        });
    });
    repo.upsert_item(&locked, true, true).unwrap();

    let upstream = Arc::new(MockWorkshopUpstream::new());
    upstream.set_fail_fetches(true);
    let mut cfg = CatalogConfig::default();
    cfg.admin.password = "admin-password".into();
    let app = build_router(ServerState::with_components(
        Arc::new(CatalogConfigStore::new(None, cfg)),
        repo.clone(),
        upstream,
    ));
    assert_eq!(
        common::status_of(
            &app,
            "DELETE",
            "/api/v1/admin/items/8222/override",
            common::admin_hdr("admin-password"),
            None
        )
        .await,
        StatusCode::OK
    );

    for id in [8221, 8222] {
        let (status, bytes) =
            json_request(&app, "GET", &format!("/api/v1/items/{id}"), vec![], None).await;
        assert_eq!(status, StatusCode::OK);
        let item: WorkshopItemRecord = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            (item.status, item.title.as_str()),
            (
                WorkshopItemStatus::PrivateOrUnavailable,
                format!("Workshop #{id}").as_str()
            )
        );
        assert!(item.description.is_none() && item.creator_name.is_none());
        assert!(item.creator_steam_id.is_none() && item.file_size.is_none());
        assert!(item.time_created.is_none() && item.time_updated.is_none());
        assert!(item.subscriptions.is_none() && item.favorites.is_none());
        assert!(item.preview_url.is_none() && item.file_url.is_none());
        assert!(item.previews.is_empty() && item.tags.is_empty() && item.dependencies.is_empty());
    }
    assert_eq!(
        repo.search(
            &SearchQuery {
                query: Some("Hidden override".into()),
                ..Default::default()
            },
            false
        )
        .unwrap()
        .total,
        0
    );

    let reopened = ServerRepo::open(&path).unwrap();
    let unlocked = reopened.get_item(WorkshopId(8222)).unwrap().unwrap();
    assert!(
        !unlocked.is_admin_override
            && unlocked.record.title == "Workshop #8222"
            && unlocked.record.file_url.is_none()
    );
}

#[test]
fn rejects_old_steam_versions_and_observations_after_a_tombstone() {
    let repo = ServerRepo::open(std::path::Path::new(":memory:")).unwrap();
    let now = Utc::now();
    let wid = WorkshopId(8401);
    let found = |wid: WorkshopId, ver, offset| {
        let url = if ver == 200 {
            "https://example.test/v2.vpk"
        } else {
            "https://example.test/v1.vpk"
        };
        let mut item = sample_item(wid.as_u64(), "Public map", ver, Some(url));
        item.fetched_at = now + Duration::seconds(offset);
        found_obs(item)
    };

    repo.apply_upstream_outcomes(&[found(wid, 200, 0)]).unwrap();
    assert_eq!(
        repo.apply_upstream_outcomes(&[
            found(wid, 100, 1),
            private_obs(wid.0, now + Duration::seconds(-1))
        ])
        .unwrap()
        .skipped_stale,
        2
    );
    let current = repo.get_item(wid).unwrap().unwrap();
    assert_eq!(
        (
            current.last_verified_at,
            current.record.file_url.as_deref(),
            current.record.time_updated
        ),
        (now, Some("https://example.test/v2.vpk"), Some(200))
    );

    repo.apply_upstream_outcomes(&[private_obs(wid.0, now + Duration::seconds(2))])
        .unwrap();
    assert_eq!(
        repo.apply_upstream_outcomes(&[found(wid, 200, 1), found(wid, 100, 3)])
            .unwrap()
            .skipped_stale,
        2
    );
    let current = repo.get_item(wid).unwrap().unwrap().record;
    assert_eq!(current.status, WorkshopItemStatus::PrivateOrUnavailable);
    assert!(current.file_url.is_none());

    let unknown = WorkshopId(8402);
    repo.apply_upstream_outcomes(&[private_obs(unknown.0, now + Duration::seconds(2))])
        .unwrap();
    repo.apply_upstream_outcomes(&[found(unknown, 200, 1)])
        .unwrap();
    assert!(repo.get_item(unknown).unwrap().is_none());

    repo.apply_upstream_outcomes(&[found(wid, 200, 4)]).unwrap();
    assert_eq!(
        repo.get_item(wid).unwrap().unwrap().record.status,
        WorkshopItemStatus::Active
    );
}

#[tokio::test]
async fn migration_keeps_legacy_rows_cache_only_until_rediscovered_by_a_feed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.db");
    let backfilled = item(9101, "Backfilled item");
    let read_through = item_with(9102, "Personal cached item", |i| {
        i.fetched_at -= Duration::hours(2)
    });
    {
        let repo = ServerRepo::open(&path).unwrap();
        seed_items(&repo, &[backfilled.clone(), read_through.clone()]);
        repo.upsert_item(
            &item_with(9103, "Admin override", |i| {
                i.source = MetadataSource::AdminOverride
            }),
            true,
            true,
        )
        .unwrap();
        repo.set_sync_state("incremental_scan", r#"{"checkpoint":100}"#)
            .unwrap();
        repo.set_sync_state("backfill_cursor", "DONE").unwrap();
        repo.set_sync_state("backfill_synced_total", "1").unwrap();
    }
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "DROP INDEX IF EXISTS idx_workshop_items_catalog_public;
             DROP INDEX IF EXISTS idx_workshop_items_catalog_public_v2;
             DROP INDEX IF EXISTS idx_workshop_items_catalog_relevance_v1;
             DROP INDEX IF EXISTS idx_workshop_items_listed_updated_v2;
             DROP INDEX IF EXISTS idx_workshop_items_listed_newest_v2;
             DROP INDEX IF EXISTS idx_workshop_items_counts_v1;
             ALTER TABLE workshop_items DROP COLUMN catalog_indexed;",
        )
        .unwrap();

    let upstream = Arc::new(MockWorkshopUpstream::new());
    let repo = Arc::new(ServerRepo::open(&path).unwrap());
    let state = catalog_default_state(ServerState::with_components(
        Arc::new(CatalogConfigStore::new(None, CatalogConfig::default())),
        repo.clone(),
        upstream.clone(),
    ));
    let app = build_router(state.clone());
    assert_eq!(search_result_ids(&app, "").await, (1, vec![9103]));
    assert_eq!(
        repo.get_item(WorkshopId(9102)).unwrap().unwrap().record,
        read_through
    );
    let sync = state.sync.status().await.unwrap();
    assert!(
        sync.high_water_time_updated.is_none()
            && sync.backfill_cursor.is_none()
            && sync.backfill_synced_total == 0
    );

    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        "*",
        None,
        1,
        vec![found_obs(backfilled)],
    );
    assert_eq!(state.sync.run_backfill_step_once().await.unwrap(), 1);
    assert_eq!(search_result_ids(&app, "").await, (2, vec![9101, 9103]));
    assert_eq!(
        search_result_ids(&app, &encode_q("personal")).await,
        (0, vec![])
    );

    let reopened = ServerRepo::open(&path).unwrap();
    assert_eq!(
        reopened
            .get_sync_state("backfill_cursor")
            .unwrap()
            .as_deref(),
        Some("DONE")
    );
    assert_eq!(reopened.search(&Default::default(), true).unwrap().total, 2);
}

#[test]
fn upgraded_v2_database_migrates_browse_expression_indexes_without_temp_btree_sort() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v2_upgrade.db");
    {
        let repo = ServerRepo::open(&path).unwrap();
        for id in 1..=5u64 {
            let rec = item_with(id, &format!("Browse {id}"), |i| {
                i.time_updated = Some(100 + id as i64);
                i.subscriptions = (id % 2 == 0).then_some(id * 100);
            });
            repo.upsert_item(&rec, false, true).unwrap();
        }
    }
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "DROP INDEX IF EXISTS idx_workshop_items_catalog_public_v2;
             DROP INDEX IF EXISTS idx_workshop_items_catalog_relevance_v1;
             CREATE INDEX idx_workshop_items_catalog_public ON workshop_items(catalog_indexed, is_listed);",
        )
        .unwrap();

    assert_eq!(
        ServerRepo::open(&path)
            .unwrap()
            .search(&Default::default(), true)
            .unwrap()
            .total,
        5
    );

    let conn = rusqlite::Connection::open(&path).unwrap();
    let legacy_exists: bool = conn
        .query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = 'idx_workshop_items_catalog_public')", [], |r| r.get(0))
        .unwrap();
    assert!(!legacy_exists, "legacy 2-column index should be dropped");

    for (order_by, expected_idx, label) in [
        ("COALESCE(w.subscriptions, 0) DESC, w.workshop_id ASC", "idx_workshop_items_catalog_public_v2", "subscription browse"),
        ("COALESCE(w.subscriptions, 0) DESC, COALESCE(w.time_updated, 0) DESC, w.workshop_id ASC", "idx_workshop_items_catalog_relevance_v1", "default relevance browse"),
    ] {
        let sql = format!(
            "SELECT w.workshop_id, w.title, COALESCE(w.subscriptions, 0),
                    COALESCE(w.time_updated, 0), COALESCE(w.time_created, 0),
                    w.status = 'active', w.is_admin_override
             FROM workshop_items w
             WHERE w.catalog_indexed = 1 AND w.is_listed = 1 AND w.file_type = 'item'
             ORDER BY {order_by}
             LIMIT 30 OFFSET 0"
        );
        let plan = explain_plan(&conn, &sql);
        assert!(plan.contains(expected_idx), "expected {expected_idx} in plan, got: {plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{label} must not sort with a temp B-tree: {plan}");
    }
}

#[tokio::test]
async fn cached_counts_covering_indexes_and_default_24h_recheck_ttl_avoid_table_scans() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("perf_check.db");
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let mut cfg = CatalogConfig::default();
    cfg.admin.password = common::ADMIN_PW.into();
    cfg.sync.enable_incremental_sync = false;
    cfg.sync.enable_read_through = false;
    assert_eq!(cfg.sync.listing_recheck_ttl_secs, 86_400);

    let repo = Arc::new(ServerRepo::open(&db_path).unwrap());
    assert_eq!(repo.reader_pool_size(), 3);
    repo.with_transaction(|tx| {
        let sync: i64 = tx.pragma_query_value(None, "synchronous", |r| r.get(0))?;
        assert_eq!(sync, 2, "the writer must commit with synchronous=FULL");
        Ok(())
    })
    .unwrap();
    let state = ServerState::with_components(
        Arc::new(CatalogConfigStore::new(None, cfg)),
        repo.clone(),
        upstream.clone(),
    );
    let app = build_router(state.clone());

    assert!(repo.try_cached_stats().is_none());
    assert_eq!(repo.stats().unwrap().total_items, 0);
    assert!(repo.try_cached_stats().is_some());

    seed_items(
        &repo,
        &[
            item_with(9801, "Recent Public Map", |i| {
                i.time_updated = Some(1_000);
                i.fetched_at -= Duration::hours(2);
            }),
            item_with(9802, "Public Collection", |i| {
                i.time_updated = Some(1_100);
                i.file_type = WorkshopFileType::Collection;
                i.fetched_at -= Duration::hours(2);
            }),
        ],
    );
    assert_eq!(
        admin_status(
            &app,
            "POST",
            "/api/v1/admin/items/9803/override",
            Some(json!({ "status": "active", "title": "Admin Locked Item", "reason": "pin" }))
        )
        .await,
        StatusCode::OK
    );
    seed_items(
        &repo,
        &[
            item_with(9804, "Will Be Removed", |i| {
                i.time_updated = Some(900);
                i.status = WorkshopItemStatus::Removed;
            }),
            item_with(9805, "Workshop #9805", |i| {
                i.time_updated = Some(800);
                i.status = WorkshopItemStatus::PrivateOrUnavailable;
            }),
        ],
    );

    let mem_stats = repo
        .try_cached_stats()
        .expect("stats must stay warm via CountsDelta");
    assert_eq!(
        (
            mem_stats.total_items,
            mem_stats.active_items,
            mem_stats.removed_items,
            mem_stats.private_items
        ),
        (5, 3, 1, 1)
    );
    assert_eq!(
        (
            mem_stats.collections_count,
            mem_stats.overridden_items,
            mem_stats.audit_logs_count
        ),
        (1, 1, 1)
    );

    assert_eq!(
        admin_status(&app, "DELETE", "/api/v1/admin/items/9803/override", None).await,
        StatusCode::OK
    );
    let after_unlock = repo.try_cached_stats().unwrap();
    assert_eq!(
        (after_unlock.overridden_items, after_unlock.audit_logs_count),
        (0, 2)
    );
    assert_eq!(
        after_unlock,
        ServerRepo::open(&db_path).unwrap().stats().unwrap()
    );

    let _workers = state.sync.spawn_background_workers().drop_guard();
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    assert_eq!(
        (
            upstream.fetch_count(WorkshopId(9801)),
            upstream.fetch_count(WorkshopId(9802))
        ),
        (0, 0)
    );
    drop(_workers);

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let recheck_plan = explain_plan(
        &conn,
        "SELECT visibility_verified_epoch, workshop_id FROM workshop_items
         WHERE visibility_verified_epoch IS NOT NULL AND visibility_verified_epoch <= 1700000000
           AND (visibility_verified_epoch, workshop_id) > (-9223372036854775808, 0)
         ORDER BY visibility_verified_epoch ASC, workshop_id ASC LIMIT 50",
    );
    assert!(
        recheck_plan.contains("COVERING INDEX idx_workshop_items_listing_recheck_v1"),
        "got: {recheck_plan}"
    );

    let admin_updated_plan = explain_plan(&conn, "SELECT w.workshop_id FROM workshop_items w ORDER BY COALESCE(w.time_updated, 0) DESC, w.workshop_id DESC LIMIT 30 OFFSET 0");
    assert!(
        admin_updated_plan.contains("idx_workshop_items_admin_updated_v1")
            && !admin_updated_plan.contains("TEMP B-TREE"),
        "{admin_updated_plan}"
    );

    conn.execute_batch(
        "WITH RECURSIVE ids(id) AS (VALUES(20000) UNION ALL SELECT id + 1 FROM ids WHERE id < 29999)
         INSERT INTO workshop_items (workshop_id, file_type, status, title, source, fetched_at, last_verified_at, time_created, time_updated, catalog_indexed, is_listed)
         SELECT id, 'item', 'active', 'Read-through only', 'steam_kit', datetime('now'), datetime('now'), 2000000000, 2000000000, 0, 1 FROM ids;",
    )
    .unwrap();
    for (column, index) in [
        ("time_updated", "idx_workshop_items_listed_updated_v2"),
        ("time_created", "idx_workshop_items_listed_newest_v2"),
    ] {
        let sql = format!(
            "SELECT w.workshop_id, w.title FROM workshop_items w
             WHERE w.catalog_indexed = 1 AND w.is_listed = 1 AND w.file_type = 'item'
             ORDER BY COALESCE(w.{column}, 0) DESC, w.workshop_id DESC LIMIT 30 OFFSET 0"
        );
        let plan = explain_plan(&conn, &sql);
        assert!(
            plan.contains(index) && !plan.contains("TEMP B-TREE"),
            "{plan}"
        );
        let mut stmt = conn.prepare(&sql).unwrap();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            assert!(row.get::<_, i64>(0).unwrap() < 20_000);
        }
        drop(rows);
        let steps = stmt.get_status(rusqlite::StatementStatus::VmStep);
        assert!(
            steps < 1_000,
            "public browse used {steps} steps for {column}"
        );
    }
}

#[test]
fn external_writes_invalidate_cached_counts_and_browse_totals() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let repo = ServerRepo::open(&path).unwrap();
    let other = ServerRepo::open(&path).unwrap();
    repo.upsert_item(&item(9901, "First item"), false, true)
        .unwrap();
    assert_eq!(repo.stats().unwrap().total_items, 1);

    other
        .upsert_item(&sample_item(9902, "Second item", 200, None), false, true)
        .unwrap();
    assert!(repo.try_cached_stats().is_none());
    let page = repo
        .search(
            &SearchQuery {
                page: 2,
                page_size: 1,
                file_type: Some(WorkshopFileType::Item),
                ..Default::default()
            },
            true,
        )
        .unwrap();
    assert_eq!(
        (
            page.total,
            page.items.len(),
            repo.stats().unwrap().total_items
        ),
        (2, 1, 2)
    );

    repo.upsert_item(&sample_item(9903, "Third item", 300, None), false, true)
        .unwrap();
    assert_eq!(repo.try_cached_stats().unwrap().total_items, 3);
}

#[tokio::test]
async fn external_writes_invalidate_cached_sync_status() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let state = ServerState::with_components(
        Arc::new(CatalogConfigStore::new(None, CatalogConfig::default())),
        Arc::new(ServerRepo::open(&path).unwrap()),
        Arc::new(MockWorkshopUpstream::new()),
    );
    let initial = state.sync.status().await.unwrap();
    assert_eq!(
        (
            initial.high_water_time_updated,
            initial.backfill_synced_total
        ),
        (None, 0)
    );

    let mut other = rusqlite::Connection::open(&path).unwrap();
    let write = other.transaction().unwrap();
    for (key, value) in [
        ("incremental_scan", r#"{"checkpoint":100}"#),
        ("backfill_cursor", "next"),
        ("backfill_synced_total", "42"),
        ("remote_workshop_total", "50"),
    ] {
        write
            .execute(
                "INSERT INTO sync_state (key, value) VALUES (?1, ?2)",
                [key, value],
            )
            .unwrap();
    }
    write.commit().unwrap();

    let updated = state.sync.status().await.unwrap();
    assert_eq!(
        (
            updated.high_water_time_updated,
            updated.backfill_cursor.as_deref(),
            updated.backfill_synced_total,
            updated.remote_workshop_total
        ),
        (Some(100), Some("next"), 42, Some(50))
    );
    assert_eq!(state.sync.status().await.unwrap(), updated);
}

#[test]
fn concurrent_readers_keep_cached_counts_warm_and_external_write_before_local_write_invalidates_delta(
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let repo = Arc::new(ServerRepo::open(&path).unwrap());
    let other = ServerRepo::open(&path).unwrap();

    repo.upsert_item(&item(9911, "First item"), false, true)
        .unwrap();
    assert_eq!(repo.stats().unwrap().total_items, 1);

    std::thread::scope(|scope| {
        for _ in 0..6 {
            let repo = Arc::clone(&repo);
            scope.spawn(move || {
                for _ in 0..40 {
                    assert_eq!(
                        repo.try_cached_stats()
                            .expect("concurrent readers must not knock out cached_counts")
                            .total_items,
                        1
                    );
                }
            });
        }
    });

    other
        .upsert_item(
            &sample_item(9912, "External second item", 200, None),
            false,
            true,
        )
        .unwrap();
    repo.upsert_item(
        &sample_item(9913, "Local third item", 300, None),
        false,
        true,
    )
    .unwrap();

    assert!(
        repo.try_cached_stats().is_none(),
        "local write after external commit must invalidate stale cached_counts"
    );
    assert_eq!(repo.stats().unwrap().total_items, 3);
    assert_eq!(repo.try_cached_stats().unwrap().total_items, 3);
}

#[test]
fn stats_and_admin_browse_use_covering_indexes_and_v3_to_v4_skips_full_table_rewrite() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("covering_counts.db");
    let repo = ServerRepo::open(&db_path).unwrap();

    seed_items(
        &repo,
        &[
            item_with(10_001, "Active Map", |i| {
                i.time_updated = Some(1_000);
                i.subscriptions = Some(2_500);
            }),
            item_with(10_002, "Active Collection", |i| {
                i.time_updated = Some(1_100);
                i.file_type = WorkshopFileType::Collection;
            }),
            item_with(10_004, "Removed Addon", |i| {
                i.time_updated = Some(900);
                i.status = WorkshopItemStatus::Removed;
            }),
        ],
    );
    repo.upsert_item(
        &item_with(10_003, "Pinned Override", |i| {
            i.time_updated = Some(1_200);
            i.source = MetadataSource::AdminOverride;
        }),
        true,
        true,
    )
    .unwrap();

    let stats = repo.stats().unwrap();
    assert_eq!(
        (
            stats.total_items,
            stats.active_items,
            stats.removed_items,
            stats.collections_count,
            stats.overridden_items
        ),
        (4, 3, 1, 1, 1)
    );
    drop(repo);

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let group_plan = explain_plan(&conn, "SELECT status, file_type, catalog_indexed, is_listed, COUNT(*) FROM workshop_items GROUP BY status, file_type, catalog_indexed, is_listed");
    assert!(
        group_plan.contains("COVERING INDEX idx_workshop_items_counts_v1")
            && !group_plan.contains("TEMP B-TREE"),
        "{group_plan}"
    );

    let override_plan = explain_plan(
        &conn,
        "SELECT COUNT(*) FROM workshop_items WHERE is_admin_override = 1",
    );
    assert!(
        override_plan.contains("COVERING INDEX idx_workshop_items_admin_override_v1"),
        "{override_plan}"
    );

    let admin_subs_plan = explain_plan(&conn, "SELECT w.workshop_id FROM workshop_items w ORDER BY COALESCE(w.subscriptions, 0) DESC, w.workshop_id ASC LIMIT 30 OFFSET 0");
    assert!(
        admin_subs_plan.contains("idx_workshop_items_admin_subs_v1")
            && !admin_subs_plan.contains("TEMP B-TREE"),
        "{admin_subs_plan}"
    );

    conn.execute(
        "UPDATE sync_state SET value = '3' WHERE key = 'data_migration_version'",
        [],
    )
    .unwrap();
    drop(conn);

    let reopened = ServerRepo::open(&db_path).unwrap();
    assert_eq!(
        reopened
            .get_sync_state("data_migration_version")
            .unwrap()
            .as_deref(),
        Some("4")
    );
    assert_eq!(reopened.stats().unwrap(), stats);
}
