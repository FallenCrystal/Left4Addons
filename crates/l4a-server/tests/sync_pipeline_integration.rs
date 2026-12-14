mod common;

use axum::http::StatusCode;
use chrono::{Duration, TimeDelta, Utc};
use common::{
    admin_status, catalog_app, found_obs, get_status, item_with, obs, private_obs, sample_item,
    search::{assert_cat, insert_query_items},
    steam_app,
};
use l4a_protocol::{MetadataSource, WorkshopId, WorkshopItemRecord, WorkshopItemStatus};
use l4a_server::{
    config::{CatalogConfig, CatalogConfigStore},
    db::ServerRepo,
    upstream::{
        MockWorkshopUpstream, QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
    },
    ServerState,
};
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn incremental_checkpoint_resumes_after_restart_and_ignores_read_through() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let mut config = CatalogConfig::default();
    config.sync.incremental_pages_per_tick = 1;
    let store = Arc::new(CatalogConfigStore::new(None, config));
    let open = || {
        ServerState::with_components(
            store.clone(),
            Arc::new(ServerRepo::open(&path).unwrap()),
            upstream.clone(),
        )
    };
    let install = |cursor, next, id, updated| {
        insert_query_items(
            &upstream,
            QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
            cursor,
            next,
            4,
            vec![found_obs(sample_item(
                id,
                "Incremental item",
                updated,
                None,
            ))],
        );
    };

    let state = open();
    install("*", None, 8101, 100);
    state.sync.run_incremental_once().await.unwrap();
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(100)
    );

    upstream.insert_item(sample_item(8102, "Read through", 999, None));
    state
        .sync
        .resolve_single_item(WorkshopId(8102), false)
        .await
        .unwrap();
    install("*", Some("next"), 8103, 300);
    install("next", Some("boundary"), 8104, 200);
    install("boundary", Some("older"), 8105, 50);

    state.sync.run_incremental_once().await.unwrap();
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(100)
    );
    drop(state);

    let state = open();
    state.sync.run_incremental_once().await.unwrap();
    assert!(state.repo.get_item(WorkshopId(8104)).unwrap().is_some());
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(100)
    );
    state.sync.run_incremental_once().await.unwrap();
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(300)
    );
}

#[tokio::test]
async fn incremental_initial_scan_resumes_v2_history_and_continues_past_an_empty_head() {
    for upgrading_v2 in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog.db");
        let upstream = Arc::new(MockWorkshopUpstream::new());
        let mut config = CatalogConfig::default();
        config.sync.incremental_pages_per_tick = 1;
        let store = Arc::new(CatalogConfigStore::new(None, config));
        let open = || {
            ServerState::with_components(
                store.clone(),
                Arc::new(ServerRepo::open(&path).unwrap()),
                upstream.clone(),
            )
        };

        for (cursor, outcomes, next) in [
            ("*", Vec::new(), Some("first")),
            (
                "first",
                vec![found_obs(sample_item(8110, "Workshop map", 200, None))],
                Some("last"),
            ),
            (
                "last",
                vec![found_obs(common::item(8111, "Older workshop map"))],
                None,
            ),
        ] {
            insert_query_items(
                &upstream,
                QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
                cursor,
                next,
                3,
                outcomes,
            );
        }

        let state = open();
        if upgrading_v2 {
            state
                .repo
                .set_sync_state(
                    "incremental_scan",
                    r#"{"checkpoint":null,"pending":{"cursor":"first","newest":300}}"#,
                )
                .unwrap();
        }
        state.sync.run_incremental_once().await.unwrap();
        assert_eq!(
            state.sync.status().await.unwrap().high_water_time_updated,
            None
        );
        drop(state);

        let state = open();
        assert_eq!(state.sync.run_incremental_once().await.unwrap(), 1);
        let id = if upgrading_v2 { 8111 } else { 8110 };
        assert!(state.repo.get_item(WorkshopId(id)).unwrap().is_some());
        assert_eq!(
            state.sync.status().await.unwrap().high_water_time_updated,
            Some(if upgrading_v2 { 300 } else { 200 })
        );
    }
}

#[tokio::test]
async fn listing_recheck_hides_restricted_metadata_without_incremental_sync() {
    let (state, upstream, app) = catalog_app();
    state
        .config_store
        .update(|cfg| {
            cfg.sync.enable_incremental_sync = false;
            cfg.sync.enable_read_through = false;
            cfg.sync.listing_recheck_ttl_secs = 3_600;
        })
        .unwrap();

    let (private_id, unlisted_id) = (WorkshopId(8601), WorkshopId(8602));
    for (id, title) in [
        (private_id, "Formerly public"),
        (unlisted_id, "Unlisted map"),
    ] {
        let rec = item_with(id.0, title, |i| {
            i.file_url = Some("https://example.test/map.vpk".into());
            i.fetched_at -= Duration::hours(2);
        });
        state.repo.upsert_item(&rec, false, true).unwrap();
    }
    assert_cat(&app, "", &[8601, 8602]).await;
    upstream.insert_outcome(private_id, private_obs(private_id.0, Utc::now()));
    upstream.insert_outcome(
        unlisted_id,
        obs(
            sample_item(
                8602,
                "Unlisted map",
                100,
                Some("https://example.test/map.vpk"),
            ),
            false,
            None,
        ),
    );

    let _workers = state.sync.spawn_background_workers().drop_guard();
    let tombstone = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let item = state.repo.get_item(private_id).unwrap().unwrap().record;
            if item.status == WorkshopItemStatus::PrivateOrUnavailable {
                break item;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(tombstone.title, "Workshop #8601");
    assert!(
        tombstone.file_url.is_none()
            && tombstone.preview_url.is_none()
            && tombstone.previews.is_empty()
    );
    assert_cat(&app, "", &[8601]).await;
    assert_cat(&app, "q=formerly", &[]).await;
    assert_cat(&app, "q=8602", &[]).await;
    assert!(state
        .sync
        .status()
        .await
        .unwrap()
        .last_incremental_at
        .is_none());
}

#[tokio::test]
async fn backfill_counts_membership_only_promotions_with_its_cursor() {
    let (state, upstream, app) = catalog_app();
    let repo = &state.repo;

    for id in [9301, 9302, 9303] {
        upstream.insert_outcome(
            WorkshopId(id),
            obs(
                sample_item(
                    id,
                    "New cache metadata",
                    200,
                    Some("https://example.test/new.vpk"),
                ),
                id != 9303,
                None,
            ),
        );
    }
    let ids = [WorkshopId(9301), WorkshopId(9302), WorkshopId(9303)];
    state.sync.resolve_batch(&ids, false).await.unwrap();
    assert_cat(&app, "", &[]).await;

    let feed_item = |id: WorkshopId, version, offset| {
        let last_verified = repo.get_item(id).unwrap().unwrap().last_verified_at;
        found_obs(WorkshopItemRecord {
            fetched_at: last_verified + Duration::seconds(offset),
            ..sample_item(id.as_u64(), "Old feed metadata", version, None)
        })
    };
    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        "*",
        Some("next"),
        3,
        vec![
            feed_item(ids[0], 200, -1),
            feed_item(ids[1], 100, 1),
            feed_item(ids[2], 200, -1),
        ],
    );

    repo.with_transaction(|tx| {
        tx.execute_batch(
            "CREATE TRIGGER fail_backfill_checkpoint BEFORE INSERT ON sync_state WHEN NEW.key = 'backfill_cursor'
             BEGIN SELECT RAISE(ABORT, 'checkpoint write failed'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    assert!(state.sync.run_backfill_step_once().await.is_err());
    assert_cat(&app, "", &[]).await;
    let sync = state.sync.status().await.unwrap();
    assert!(sync.backfill_cursor.is_none() && sync.backfill_synced_total == 0);

    repo.with_transaction(|tx| Ok(tx.execute_batch("DROP TRIGGER fail_backfill_checkpoint")?))
        .unwrap();
    assert_eq!(state.sync.run_backfill_step_once().await.unwrap(), 2);
    let sync = state.sync.status().await.unwrap();
    assert_eq!(
        (sync.backfill_cursor.as_deref(), sync.backfill_synced_total),
        (Some("next"), 2)
    );
    assert_cat(&app, "q=new+cache", &[9301, 9302]).await;
    for id in &ids[..2] {
        let rec = repo.get_item(*id).unwrap().unwrap().record;
        assert_eq!(
            (
                rec.title.as_str(),
                rec.time_updated,
                rec.file_url.as_deref()
            ),
            (
                "New cache metadata",
                Some(200),
                Some("https://example.test/new.vpk")
            )
        );
    }
}

#[tokio::test]
async fn backfill_advances_across_empty_pages_and_stops_on_terminal_or_stalled_cursors() {
    let (state, upstream, app) = catalog_app();

    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        "*",
        Some("cursor_page_empty_gap"),
        1,
        Vec::new(),
    );
    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        "cursor_page_empty_gap",
        Some("cursor_page_empty_gap"),
        1,
        vec![found_obs(sample_item(7701, "After Empty Page", 500, None))],
    );

    assert_eq!(state.sync.run_backfill_step_once().await.unwrap(), 0);
    let after_first = state.sync.status().await.unwrap();
    assert_eq!(
        (
            after_first.backfill_cursor.as_deref(),
            after_first.remote_workshop_total
        ),
        (Some("cursor_page_empty_gap"), Some(1))
    );

    assert_eq!(state.sync.run_backfill_step_once().await.unwrap(), 1);
    let after_second = state.sync.status().await.unwrap();
    assert_eq!(
        (
            after_second.backfill_cursor.as_deref(),
            after_second.backfill_synced_total
        ),
        (Some("DONE"), 1)
    );
    assert_cat(&app, "", &[7701]).await;
}

#[tokio::test]
async fn incremental_sync_bootstraps_skips_replays_and_retries_a_stalled_cursor() {
    let (state, upstream, _) = steam_app();
    state
        .config_store
        .update(|cfg| cfg.sync.incremental_pages_per_tick = 2)
        .unwrap();

    let first = sample_item(9701, "Inc P1", 5_000, Some("https://example.test/1.vpk"));
    let second = sample_item(9702, "Inc P2", 4_900, Some("https://example.test/2.vpk"));
    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        "*",
        Some("c_p2"),
        3,
        vec![found_obs(first.clone())],
    );
    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        "c_p2",
        Some("c_p3"),
        3,
        vec![found_obs(second.clone())],
    );
    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        "c_p3",
        None,
        3,
        vec![found_obs(sample_item(
            9703,
            "Inc P3 Deep History",
            1_000,
            None,
        ))],
    );

    assert_eq!(state.sync.run_incremental_once().await.unwrap(), 2);
    assert!(state.repo.get_item(WorkshopId(9703)).unwrap().is_none());
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(5_000)
    );

    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        "*",
        Some("c_p3"),
        3,
        vec![found_obs(first), found_obs(second)],
    );
    let seq_before_replay = state.repo.write_seq();
    assert_eq!(state.sync.run_incremental_once().await.unwrap(), 0);
    assert_eq!(
        state.repo.write_seq(),
        seq_before_replay,
        "replaying the same observations must leave the SQLite writer idle"
    );

    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        "*",
        Some("stalled_cursor"),
        5,
        vec![found_obs(sample_item(9704, "Inc Burst 1", 6_000, None))],
    );
    let stalled_item = sample_item(9705, "Inc Burst 2", 5_800, None);
    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        "stalled_cursor",
        Some("stalled_cursor"),
        5,
        vec![found_obs(stalled_item.clone())],
    );

    let stalled_err = state.sync.run_incremental_once().await.unwrap_err();
    assert!(stalled_err.to_string().contains("游标"));
    assert!(
        state.repo.get_item(WorkshopId(9704)).unwrap().is_some()
            && state.repo.get_item(WorkshopId(9705)).unwrap().is_some()
    );
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(5_000)
    );

    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        "stalled_cursor",
        Some("boundary"),
        5,
        vec![found_obs(stalled_item)],
    );
    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        "boundary",
        Some("done"),
        5,
        vec![found_obs(sample_item(9706, "Inc Burst 3", 5_500, None))],
    );
    state.sync.run_incremental_once().await.unwrap();
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(5_000)
    );
    state.sync.run_incremental_once().await.unwrap();
    assert!(state.repo.get_item(WorkshopId(9706)).unwrap().is_some());
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(6_000)
    );
}

#[tokio::test]
async fn incremental_scan_resumes_past_forty_pages_and_covers_checkpoint_ties() {
    let (state, upstream, _) = steam_app();
    state
        .config_store
        .update(|cfg| cfg.sync.incremental_pages_per_tick = 20)
        .unwrap();
    state
        .repo
        .set_sync_state("incremental_scan", r#"{"checkpoint":100}"#)
        .unwrap();

    for page in 1..=42 {
        let cursor = if page == 1 {
            "*".into()
        } else {
            page.to_string()
        };
        let updated = match page {
            41 => 100,
            42 => 99,
            _ => 400 - page as i64,
        };
        insert_query_items(
            &upstream,
            QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
            &cursor,
            Some(&(page + 1).to_string()),
            43,
            vec![found_obs(sample_item(
                10_000 + page,
                "Burst update",
                updated,
                None,
            ))],
        );
    }
    for _ in 0..2 {
        assert_eq!(state.sync.run_incremental_once().await.unwrap(), 20);
        assert_eq!(
            state.sync.status().await.unwrap().high_water_time_updated,
            Some(100)
        );
    }
    assert_eq!(state.sync.run_incremental_once().await.unwrap(), 2);
    assert!(
        state.repo.get_item(WorkshopId(10_041)).unwrap().is_some()
            && state.repo.get_item(WorkshopId(10_042)).unwrap().is_some()
    );
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(399)
    );
}

#[tokio::test]
async fn unchanged_incremental_observation_outorders_an_older_restriction() {
    for mixed_page in [false, true] {
        let (state, upstream, _) = steam_app();
        let mut item = sample_item(9711, "Stable item", 200, None);
        state.repo.upsert_item(&item, false, true).unwrap();
        let wid = item.workshop_id;
        let older_observation = item.fetched_at + TimeDelta::seconds(1);
        item.fetched_at += TimeDelta::seconds(2);
        let latest_observation = item.fetched_at;
        let mut outcomes = vec![found_obs(item)];
        if mixed_page {
            outcomes.push(found_obs(common::item(9712, "New item")));
        }
        insert_query_items(
            &upstream,
            QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
            "*",
            None,
            outcomes.len() as u64,
            outcomes,
        );
        state.sync.run_incremental_once().await.unwrap();

        assert_eq!(
            state
                .repo
                .apply_upstream_outcomes(&[private_obs(wid.0, older_observation)])
                .unwrap()
                .skipped_stale,
            1
        );
        let stored = state.repo.get_item(wid).unwrap().unwrap();
        assert_eq!(
            (
                stored.record.status,
                stored.last_verified_at,
                stored.visibility_verified_at
            ),
            (
                WorkshopItemStatus::Active,
                latest_observation,
                latest_observation
            )
        );
        assert_eq!(state.repo.list_revisions(wid).unwrap().len(), 1);
    }
}

#[tokio::test]
async fn stale_public_feed_on_unlisted_cache_and_overridden_negative_markers_leave_writer_idle() {
    let (state, upstream, app) = steam_app();

    let mut newer_unlisted = sample_item(9950, "Author Unlisted v2", 500, None);
    let initial_time = newer_unlisted.fetched_at;
    upstream.insert_outcome(
        WorkshopId(9950),
        obs(newer_unlisted.clone(), false, Some(550)),
    );
    assert_eq!(get_status(&app, "/api/v1/items/9950").await, StatusCode::OK);
    assert_eq!(
        state
            .repo
            .get_item(WorkshopId(9950))
            .unwrap()
            .unwrap()
            .is_listed,
        Some(false)
    );

    upstream.insert_outcome(WorkshopId(9951), private_obs(9951, initial_time));
    assert_eq!(
        get_status(&app, "/api/v1/items/9951").await,
        StatusCode::NOT_FOUND
    );

    assert_eq!(
        admin_status(
            &app,
            "POST",
            "/api/v1/admin/items/9951/override",
            Some(json!({ "status": "active", "title": "Pinned Item", "reason": "rescue" }))
        )
        .await,
        StatusCode::OK
    );

    state
        .repo
        .set_sync_state("incremental_scan", r#"{"checkpoint":450,"pending":null}"#)
        .unwrap();
    newer_unlisted.time_updated = Some(400);
    newer_unlisted.fetched_at = initial_time + TimeDelta::seconds(30);
    let feed_9951 = item_with(9951, "Upstream Pinned", |i| {
        i.time_updated = Some(350);
        i.fetched_at = initial_time + TimeDelta::seconds(30);
    });
    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        "*",
        None,
        0,
        vec![found_obs(newer_unlisted), found_obs(feed_9951)],
    );

    let seq_before = state.repo.write_seq();
    assert_eq!(state.sync.run_incremental_once().await.unwrap(), 0);
    assert_eq!(state.repo.write_seq(), seq_before, "stale public feed on unlisted cache and overridden former-negative item must skip SQLite writer");
    assert_eq!(
        state
            .repo
            .get_item(WorkshopId(9950))
            .unwrap()
            .unwrap()
            .is_listed,
        Some(false)
    );

    let current_updated = state
        .repo
        .get_item(WorkshopId(9951))
        .unwrap()
        .unwrap()
        .record
        .time_updated;
    let identical_upstream = item_with(9951, "Pinned Item", |i| {
        i.time_updated = current_updated;
        i.fetched_at = Utc::now() + TimeDelta::seconds(5);
    });
    upstream.insert_outcome(WorkshopId(9951), found_obs(identical_upstream));
    assert_eq!(
        admin_status(&app, "DELETE", "/api/v1/admin/items/9951/override", None).await,
        StatusCode::OK
    );
    assert_eq!(
        state
            .repo
            .get_item(WorkshopId(9951))
            .unwrap()
            .unwrap()
            .record
            .source,
        MetadataSource::SteamKit
    );
}
