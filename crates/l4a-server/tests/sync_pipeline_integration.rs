mod common;

use axum::http::StatusCode;
use chrono::Utc;
use common::{catalog_default_state, json_request, sample_item, search::search_result_ids};
use l4a_protocol::{
    MetadataSource, WorkshopFetchOutcome, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use l4a_server::{
    build_router,
    config::{CatalogConfig, CatalogConfigStore},
    db::ServerRepo,
    upstream::{
        MockWorkshopUpstream, WorkshopObservation, WorkshopQueryPage, MATCHING_FILE_TYPE_ITEMS,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE, QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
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
    let page = |id, updated, next: Option<&str>| WorkshopQueryPage {
        total: 4,
        next_cursor: next.map(str::to_owned),
        outcomes: vec![WorkshopFetchOutcome::Found {
            item: sample_item(id, "Incremental item", updated, None),
        }
        .into()],
    };
    let install = |cursor, page| {
        upstream.insert_query_page(
            QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
            MATCHING_FILE_TYPE_ITEMS,
            cursor,
            page,
        );
    };

    let state = open();
    install("*", page(8101, 100, None));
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
    install("*", page(8103, 300, Some("next")));
    install("next", page(8104, 200, Some("boundary")));
    install("boundary", page(8105, 50, Some("older")));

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

        for (cursor, observations, next) in [
            ("*", Vec::new(), Some("first")),
            (
                "first",
                vec![WorkshopFetchOutcome::Found {
                    item: sample_item(8110, "Workshop map", 200, None),
                }
                .into()],
                Some("last"),
            ),
            (
                "last",
                vec![WorkshopFetchOutcome::Found {
                    item: sample_item(8111, "Older workshop map", 100, None),
                }
                .into()],
                None,
            ),
        ] {
            upstream.insert_query_page(
                QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
                MATCHING_FILE_TYPE_ITEMS,
                cursor,
                WorkshopQueryPage {
                    total: 3,
                    next_cursor: next.map(str::to_owned),
                    outcomes: observations,
                },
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
        let status = state.sync.status().await.unwrap();
        let id = if upgrading_v2 { 8111 } else { 8110 };
        assert!(state.repo.get_item(WorkshopId(id)).unwrap().is_some());
        assert_eq!(
            status.high_water_time_updated,
            Some(if upgrading_v2 { 300 } else { 200 })
        );
    }
}

#[tokio::test]
async fn listing_recheck_hides_restricted_metadata_without_incremental_sync() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state = catalog_default_state(
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap(),
    );
    state
        .config_store
        .update(|cfg| {
            cfg.sync.enable_incremental_sync = false;
            cfg.sync.enable_read_through = false;
            cfg.sync.listing_recheck_ttl_secs = 3_600;
        })
        .unwrap();
    let app = build_router(state.clone());

    let private_id = WorkshopId(8601);
    let unlisted_id = WorkshopId(8602);
    for (id, title) in [
        (private_id, "Formerly public"),
        (unlisted_id, "Unlisted map"),
    ] {
        let mut item = sample_item(
            id.as_u64(),
            title,
            100,
            Some("https://example.test/map.vpk"),
        );
        item.fetched_at -= chrono::Duration::hours(2);
        state.repo.upsert_item(&item, false, true).unwrap();
    }
    assert_eq!(search_result_ids(&app, "").await, (2, vec![8601, 8602]));
    upstream.insert_outcome(
        private_id,
        WorkshopFetchOutcome::PrivateOrUnavailable {
            workshop_id: private_id,
            source: MetadataSource::SteamKit,
            observed_at: Utc::now(),
            reason: None,
        },
    );
    upstream.insert_outcome(
        unlisted_id,
        WorkshopObservation {
            outcome: WorkshopFetchOutcome::Found {
                item: sample_item(
                    8602,
                    "Unlisted map",
                    100,
                    Some("https://example.test/map.vpk"),
                ),
            },
            listed: false,
            consumer_appid: None,
        },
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
    assert!(tombstone.file_url.is_none());
    assert!(tombstone.preview_url.is_none());
    assert!(tombstone.previews.is_empty());
    assert_eq!(search_result_ids(&app, "").await, (1, vec![8601]));
    assert_eq!(search_result_ids(&app, "q=formerly").await, (0, vec![]));
    assert_eq!(search_result_ids(&app, "q=8602").await, (0, vec![]));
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
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state = catalog_default_state(
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap(),
    );
    let app = build_router(state.clone());
    let repo = &state.repo;

    for id in [9301, 9302, 9303] {
        upstream.insert_outcome(
            WorkshopId(id),
            WorkshopObservation {
                outcome: WorkshopFetchOutcome::Found {
                    item: sample_item(
                        id,
                        "New cache metadata",
                        200,
                        Some("https://example.test/new.vpk"),
                    ),
                },
                listed: id != 9303,
                consumer_appid: None,
            },
        );
    }
    let ids = [WorkshopId(9301), WorkshopId(9302), WorkshopId(9303)];
    state.sync.resolve_batch(&ids, false).await.unwrap();
    assert_eq!(search_result_ids(&app, "").await, (0, vec![]));

    let feed_item = |id: WorkshopId, version, offset| {
        let last_verified = repo.get_item(id).unwrap().unwrap().last_verified_at;
        WorkshopFetchOutcome::Found {
            item: WorkshopItemRecord {
                fetched_at: last_verified + chrono::Duration::seconds(offset),
                ..sample_item(id.as_u64(), "Old feed metadata", version, None)
            },
        }
        .into()
    };
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 3,
            next_cursor: Some("next".into()),
            outcomes: vec![
                feed_item(ids[0], 200, -1),
                feed_item(ids[1], 100, 1),
                feed_item(ids[2], 200, -1),
            ],
        },
    );

    // Fail checkpointing after the page has been applied, then retry the same stale snapshots.
    repo.with_transaction(|tx| {
        tx.execute_batch(
            "CREATE TRIGGER fail_backfill_checkpoint BEFORE INSERT ON sync_state
             WHEN NEW.key = 'backfill_cursor'
             BEGIN SELECT RAISE(ABORT, 'checkpoint write failed'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    assert!(state.sync.run_backfill_step_once().await.is_err());
    assert_eq!(search_result_ids(&app, "").await, (0, vec![]));
    let sync = state.sync.status().await.unwrap();
    assert!(sync.backfill_cursor.is_none());
    assert_eq!(sync.backfill_synced_total, 0);

    repo.with_transaction(|tx| {
        tx.execute_batch("DROP TRIGGER fail_backfill_checkpoint")?;
        Ok(())
    })
    .unwrap();
    assert_eq!(state.sync.run_backfill_step_once().await.unwrap(), 2);
    let sync = state.sync.status().await.unwrap();
    assert_eq!(sync.backfill_cursor.as_deref(), Some("next"));
    assert_eq!(sync.backfill_synced_total, 2);
    assert_eq!(
        search_result_ids(&app, "q=new+cache").await,
        (2, vec![9301, 9302])
    );
    for id in &ids[..2] {
        let item = repo.get_item(*id).unwrap().unwrap().record;
        assert_eq!(item.title, "New cache metadata");
        assert_eq!(item.time_updated, Some(200));
        assert_eq!(
            item.file_url.as_deref(),
            Some("https://example.test/new.vpk")
        );
    }
}

#[tokio::test]
async fn backfill_advances_across_empty_pages_and_stops_on_terminal_or_stalled_cursors() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state = catalog_default_state(
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap(),
    );

    // Page 1 at "*" has 0 outcomes but supplies a valid new continuation cursor.
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 1,
            next_cursor: Some("cursor_page_empty_gap".into()),
            outcomes: Vec::new(),
        },
    );
    // Page 2 supplies an item and then stalls by repeating the same cursor.
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "cursor_page_empty_gap",
        WorkshopQueryPage {
            total: 1,
            next_cursor: Some("cursor_page_empty_gap".into()),
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: sample_item(7701, "After Empty Page", 500, None),
            }
            .into()],
        },
    );

    assert_eq!(state.sync.run_backfill_step_once().await.unwrap(), 0);
    let after_first = state.sync.status().await.unwrap();
    assert_eq!(
        after_first.backfill_cursor.as_deref(),
        Some("cursor_page_empty_gap")
    );
    assert_eq!(after_first.remote_workshop_total, Some(1));

    assert_eq!(state.sync.run_backfill_step_once().await.unwrap(), 1);
    let after_second = state.sync.status().await.unwrap();
    assert_eq!(after_second.backfill_cursor.as_deref(), Some("DONE"));
    assert_eq!(after_second.backfill_synced_total, 1);

    let app = build_router(state);
    assert_eq!(search_result_ids(&app, "").await, (1, vec![7701]));
}

#[tokio::test]
async fn incremental_sync_bootstraps_skips_replays_and_retries_a_stalled_cursor() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| {
            cfg.sync.incremental_pages_per_tick = 2;
        })
        .unwrap();

    // Multi-page Workshop feed when `checkpoint` is initially `None`:
    // Page 1 ("*") -> Page 2 ("c_p2") -> Page 3 ("c_p3").
    let first = sample_item(9701, "Inc P1", 5_000, Some("https://example.test/1.vpk"));
    let second = sample_item(9702, "Inc P2", 4_900, Some("https://example.test/2.vpk"));
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 3,
            next_cursor: Some("c_p2".into()),
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: first.clone(),
            }
            .into()],
        },
    );
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "c_p2",
        WorkshopQueryPage {
            total: 3,
            next_cursor: Some("c_p3".into()),
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: second.clone(),
            }
            .into()],
        },
    );
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "c_p3",
        WorkshopQueryPage {
            total: 3,
            next_cursor: None,
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: sample_item(9703, "Inc P3 Deep History", 1_000, None),
            }
            .into()],
        },
    );

    // 1. Initial tick stops after `incremental_pages_per_tick` (2 pages) and establishes
    //    `high_water_time_updated = Some(5_000)` instead of crawling historical page 3.
    let upserted = state.sync.run_incremental_once().await.unwrap();
    assert_eq!(upserted, 2);
    assert!(state.repo.get_item(WorkshopId(9703)).unwrap().is_none());
    let sync_status = state.sync.status().await.unwrap();
    assert_eq!(sync_status.high_water_time_updated, Some(5_000));

    // 2. Make page 1 contain [5_000, 4_900] so `page_oldest (4_900) < checkpoint (5_000)`.
    //    Replaying the same observations skips the writer and unchanged
    //    `sync_state` writes, leaving `repo.write_seq()` completely untouched!
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 3,
            next_cursor: Some("c_p3".into()),
            outcomes: vec![
                WorkshopFetchOutcome::Found { item: first }.into(),
                WorkshopFetchOutcome::Found { item: second }.into(),
            ],
        },
    );
    let seq_before_replay = state.repo.write_seq();
    let replay_upserted = state.sync.run_incremental_once().await.unwrap();
    assert_eq!(replay_upserted, 0);
    assert_eq!(
        state.repo.write_seq(),
        seq_before_replay,
        "replaying the same observations must leave the SQLite writer idle"
    );

    // 3. A stall before the old checkpoint must keep that checkpoint for a retry.
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 5,
            next_cursor: Some("stalled_cursor".into()),
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: sample_item(9704, "Inc Burst 1", 6_000, None),
            }
            .into()],
        },
    );
    let stalled_page = WorkshopQueryPage {
        total: 5,
        next_cursor: Some("stalled_cursor".into()),
        outcomes: vec![WorkshopFetchOutcome::Found {
            item: sample_item(9705, "Inc Burst 2", 5_800, None),
        }
        .into()],
    };
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "stalled_cursor",
        stalled_page.clone(),
    );
    let stalled_err = state.sync.run_incremental_once().await.unwrap_err();
    assert!(stalled_err.to_string().contains("游标"));
    assert!(state.repo.get_item(WorkshopId(9704)).unwrap().is_some());
    assert!(state.repo.get_item(WorkshopId(9705)).unwrap().is_some());
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(5_000)
    );

    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "stalled_cursor",
        WorkshopQueryPage {
            next_cursor: Some("boundary".into()),
            ..stalled_page
        },
    );
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "boundary",
        WorkshopQueryPage {
            total: 5,
            next_cursor: Some("done".into()),
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: sample_item(9706, "Inc Burst 3", 5_500, None),
            }
            .into()],
        },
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
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state = ServerState::in_memory_with_upstream("admin-password", upstream.clone()).unwrap();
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
        let item = sample_item(10_000 + page, "Burst update", updated, None);
        upstream.insert_query_page(
            QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
            MATCHING_FILE_TYPE_ITEMS,
            &cursor,
            WorkshopQueryPage {
                total: 43,
                next_cursor: Some((page + 1).to_string()),
                outcomes: vec![WorkshopFetchOutcome::Found { item }.into()],
            },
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
    assert!(state.repo.get_item(WorkshopId(10_041)).unwrap().is_some());
    assert!(state.repo.get_item(WorkshopId(10_042)).unwrap().is_some());
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(399)
    );
}

#[tokio::test]
async fn unchanged_incremental_observation_outorders_an_older_restriction() {
    // Exercise both an all-unchanged page and one that already needs the writer.
    for mixed_page in [false, true] {
        let upstream = Arc::new(MockWorkshopUpstream::new());
        let state =
            ServerState::in_memory_with_upstream("admin-password", upstream.clone()).unwrap();
        let mut item = sample_item(9711, "Stable item", 200, None);
        state.repo.upsert_item(&item, false, true).unwrap();
        let wid = item.workshop_id;
        let older_observation = item.fetched_at + chrono::TimeDelta::seconds(1);
        item.fetched_at += chrono::TimeDelta::seconds(2);
        let latest_observation = item.fetched_at;
        let mut outcomes = vec![WorkshopFetchOutcome::Found { item }.into()];
        if mixed_page {
            outcomes.push(
                WorkshopFetchOutcome::Found {
                    item: sample_item(9712, "New item", 100, None),
                }
                .into(),
            );
        }
        upstream.insert_query_page(
            QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
            MATCHING_FILE_TYPE_ITEMS,
            "*",
            WorkshopQueryPage {
                total: outcomes.len() as u64,
                next_cursor: None,
                outcomes,
            },
        );
        state.sync.run_incremental_once().await.unwrap();

        let summary = state
            .repo
            .apply_upstream_outcomes(&[WorkshopFetchOutcome::PrivateOrUnavailable {
                workshop_id: wid,
                source: MetadataSource::SteamKit,
                observed_at: older_observation,
                reason: None,
            }
            .into()])
            .unwrap();
        assert_eq!(summary.skipped_stale, 1);
        let stored = state.repo.get_item(wid).unwrap().unwrap();
        assert_eq!(stored.record.status, WorkshopItemStatus::Active);
        assert_eq!(stored.last_verified_at, latest_observation);
        assert_eq!(stored.visibility_verified_at, latest_observation);
        assert_eq!(state.repo.list_revisions(wid).unwrap().len(), 1);
    }
}

#[tokio::test]
async fn stale_public_feed_on_unlisted_cache_and_overridden_negative_markers_leave_writer_idle() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let app = build_router(state.clone());

    // 1. Cache a newer unlisted revision (time_updated = 500) via Read-Through (`CacheOnly`).
    let mut newer_unlisted = sample_item(9950, "Author Unlisted v2", 500, None);
    let initial_time = newer_unlisted.fetched_at;
    upstream.insert_outcome(
        WorkshopId(9950),
        WorkshopObservation {
            outcome: WorkshopFetchOutcome::Found {
                item: newer_unlisted.clone(),
            },
            listed: false,
            consumer_appid: Some(550),
        },
    );
    let (status, _) = json_request(&app, "GET", "/api/v1/items/9950", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        state
            .repo
            .get_item(WorkshopId(9950))
            .unwrap()
            .unwrap()
            .is_listed,
        Some(false)
    );

    // 2. Record a `negative_cache` marker for unknown item #9951, then lock an admin override on #9951.
    upstream.insert_outcome(
        WorkshopId(9951),
        WorkshopFetchOutcome::PrivateOrUnavailable {
            workshop_id: WorkshopId(9951),
            source: MetadataSource::SteamKit,
            observed_at: initial_time,
            reason: Some("restricted".into()),
        },
    );
    let (status, _) = json_request(&app, "GET", "/api/v1/items/9951", vec![], None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/admin/items/9951/override",
        vec![("X-Admin-Token", "test-admin-password")],
        Some(json!({ "status": "active", "title": "Pinned Item", "reason": "rescue" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 3. Seed incremental feed past checkpoint with:
    //    - #9950 at an OLDER Steam version (time_updated = 400 < 500) but NEWER `observed_at` and `listed = true`,
    //    - #9951 (overridden, formerly in `negative_cache`).
    state
        .repo
        .set_sync_state("incremental_scan", r#"{"checkpoint":450,"pending":null}"#)
        .unwrap();
    newer_unlisted.time_updated = Some(400);
    newer_unlisted.fetched_at = initial_time + chrono::TimeDelta::seconds(30);
    let mut feed_9951 = sample_item(9951, "Upstream Pinned", 350, None);
    feed_9951.fetched_at = initial_time + chrono::TimeDelta::seconds(30);
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 0,
            next_cursor: None,
            outcomes: vec![
                WorkshopFetchOutcome::Found {
                    item: newer_unlisted,
                }
                .into(),
                WorkshopFetchOutcome::Found { item: feed_9951 }.into(),
            ],
        },
    );

    let seq_before = state.repo.write_seq();
    let upserted = state.sync.run_incremental_once().await.unwrap();
    assert_eq!(upserted, 0);
    assert_eq!(
        state.repo.write_seq(),
        seq_before,
        "stale public feed on unlisted cache and overridden former-negative item must skip SQLite writer"
    );
    let stored_9950 = state.repo.get_item(WorkshopId(9950)).unwrap().unwrap();
    assert_eq!(stored_9950.is_listed, Some(false));

    // 4. Unlock #9951 (`source = 'catalog_server'`) and refresh with identical upstream metadata:
    //    `source` must transition back to `SteamKit`.
    let mut identical_upstream = sample_item(9951, "Pinned Item", 0, None);
    identical_upstream.time_updated = state
        .repo
        .get_item(WorkshopId(9951))
        .unwrap()
        .unwrap()
        .record
        .time_updated;
    identical_upstream.fetched_at = Utc::now() + chrono::TimeDelta::seconds(5);
    upstream.insert_outcome(
        WorkshopId(9951),
        WorkshopFetchOutcome::Found {
            item: identical_upstream,
        },
    );
    let (status, _) = json_request(
        &app,
        "DELETE",
        "/api/v1/admin/items/9951/override",
        vec![("X-Admin-Token", "test-admin-password")],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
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
