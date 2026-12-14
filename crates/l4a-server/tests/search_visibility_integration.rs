mod common;

use axum::http::StatusCode;
use chrono::Utc;
use common::{
    catalog_default_state, json_request, sample_item,
    search::{search_result_ids, search_with_mode, steam_req},
};
use l4a_protocol::{
    BatchItemsResponse, MetadataSource, SearchResponse, WorkshopFetchOutcome, WorkshopId,
    WorkshopItemRecord, WorkshopItemStatus,
};
use l4a_server::{
    build_router,
    upstream::{
        MockWorkshopUpstream, WorkshopObservation, WorkshopQueryPage, MATCHING_FILE_TYPE_ITEMS,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE, QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
        QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
    },
    ServerState,
};
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn restricted_details_stay_out_of_public_item_and_search_responses() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state = catalog_default_state(
        ServerState::in_memory_with_upstream("admin-password", upstream.clone()).unwrap(),
    );
    let app = build_router(state.clone());
    let public = sample_item(8201, "Public title", 100, None);
    state.repo.upsert_item(&public, false, true).unwrap();

    let mut private = sample_item(
        8201,
        "Account only",
        200,
        Some("https://example.test/private"),
    );
    private.status = WorkshopItemStatus::PrivateOrUnavailable;
    upstream.insert_item(private);
    let (status, bytes) =
        json_request(&app, "GET", "/api/v1/items/8201?refresh=true", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let item: WorkshopItemRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(item.status, WorkshopItemStatus::PrivateOrUnavailable);
    assert_eq!(item.source, MetadataSource::CatalogServer);
    assert_eq!(item.title, "Workshop #8201");
    assert!(item.file_url.is_none());
    assert!(item.preview_url.is_none());

    let (status, bytes) =
        json_request(&app, "GET", "/api/v1/items/search?q=8201", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let results: SearchResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(results.items.len(), 1);
    assert_eq!(results.items[0].source, MetadataSource::CatalogServer);
    assert_eq!(results.items[0].title, "Workshop #8201");

    // Scrubbed private metadata must not linger in the FTS5 search index either.
    for leaked in ["Public", "Account"] {
        let (status, bytes) = json_request(
            &app,
            "GET",
            &format!("/api/v1/items/search?q={leaked}"),
            vec![],
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let results: SearchResponse = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            results.total, 0,
            "scrubbed term {leaked} leaked into search"
        );
    }
}

#[tokio::test]
async fn public_search_keeps_indexed_items_past_ttl_and_excludes_read_through_and_unlisted() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state = catalog_default_state(
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap(),
    );
    let app = build_router(state.clone());

    // 1. An indexed catalog item older than item_ttl_secs stays visible in public homepage & search.
    let older_indexed = WorkshopItemRecord {
        fetched_at: Utc::now() - chrono::Duration::hours(2),
        subscriptions: Some(250_000),
        ..sample_item(
            8501,
            "Map indexed earlier",
            100,
            Some("https://example.test/old.vpk"),
        )
    };
    state.repo.upsert_item(&older_indexed, false, true).unwrap();
    let mut newer_indexed = sample_item(8502, "Map indexed recently", 200, None);
    newer_indexed.subscriptions = Some(10_000);
    state.repo.upsert_item(&newer_indexed, false, true).unwrap();

    // 2. A client read-through pull (e.g. syncing a user's installed addons) caches items for ID lookup,
    //    but MUST NOT place them onto the public Workshop homepage or search results.
    let mut installed_addon_a = sample_item(
        8504,
        "Map personal installed A",
        350,
        Some("https://example.test/installed_a.vpk"),
    );
    installed_addon_a.subscriptions = Some(9_000_000);
    let mut installed_addon_b = sample_item(
        8505,
        "Map personal installed B",
        360,
        Some("https://example.test/installed_b.vpk"),
    );
    installed_addon_b.subscriptions = Some(8_000_000);
    upstream.insert_item(installed_addon_a.clone());
    upstream.insert_item(installed_addon_b);
    upstream.insert_outcome(
        WorkshopId(8503),
        WorkshopObservation {
            outcome: WorkshopFetchOutcome::Found {
                item: sample_item(
                    8503,
                    "Map unlisted",
                    300,
                    Some("https://example.test/unlisted.vpk"),
                ),
            },
            listed: false,
            consumer_appid: None,
        },
    );

    // Client pulls installed addons via batch read-through and unlisted item via direct GET.
    let (status, batch_bytes) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(json!({ "ids": ["8504", "8505"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let batch: BatchItemsResponse = serde_json::from_slice(&batch_bytes).unwrap();
    assert_eq!(batch.items.len(), 2);
    assert_eq!(upstream.fetch_count(WorkshopId(8504)), 1);

    // Subsequent direct lookup hits SQLite cache without hitting upstream again.
    let (status, _) = json_request(&app, "GET", "/api/v1/items/8504", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(upstream.fetch_count(WorkshopId(8504)), 1);

    // Direct lookup of unlisted item still works.
    let (status, data) =
        json_request(&app, "GET", "/api/v1/items/8503?refresh=true", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let unlisted_item: WorkshopItemRecord = serde_json::from_slice(&data).unwrap();
    assert!(unlisted_item.file_url.is_some());

    // Public Workshop homepage (no query) shows ONLY catalog-indexed items (including >TTL item 8501),
    // and NONE of the read-through-only installed addons or unlisted items.
    assert_eq!(search_result_ids(&app, "").await, (2, vec![8501, 8502]));
    assert_eq!(
        search_result_ids(&app, "q=map").await,
        (2, vec![8501, 8502])
    );
    assert_eq!(search_result_ids(&app, "q=personal").await, (0, vec![]));

    // Refreshing an already-indexed item via read-through does not displace other older indexed items.
    upstream.insert_item(newer_indexed.clone());
    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(json!({ "ids": ["8502"], "forceRefresh": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(search_result_ids(&app, "").await, (2, vec![8501, 8502]));

    // Admin search still sees all cached rows (indexed + read-through + unlisted).
    let (status, data) = json_request(
        &app,
        "GET",
        "/api/v1/admin/items/search?q=map",
        vec![("X-Admin-Token", "test-admin-password")],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items: SearchResponse = serde_json::from_slice(&data).unwrap();
    assert_eq!(items.total, 5);

    // Admin single-item refresh preserves cache-only status and does NOT leak read-through item onto homepage.
    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/admin/items/8505/refresh",
        vec![("X-Admin-Token", "test-admin-password")],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(search_result_ids(&app, "").await, (2, vec![8501, 8502]));

    // The public feed can promote an entry even when the ID lookup has a newer snapshot.
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: WorkshopItemRecord {
                    fetched_at: installed_addon_a.fetched_at - chrono::Duration::seconds(1),
                    ..installed_addon_a
                },
            }
            .into()],
        },
    );
    assert_eq!(state.sync.run_incremental_once().await.unwrap(), 1);
    assert_eq!(
        search_result_ids(&app, "").await,
        (3, vec![8504, 8501, 8502])
    );

    // Admin overrides publish a listed cache entry while preserving an unlisted entry's visibility.
    for id in [8505, 8503] {
        let (status, _) = json_request(
            &app,
            "POST",
            &format!("/api/v1/admin/items/{id}/override"),
            vec![("X-Admin-Token", "test-admin-password")],
            Some(json!({ "status": "active", "title": "Curated map" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    assert_eq!(search_result_ids(&app, "q=curated").await, (1, vec![8505]));
}

#[tokio::test]
async fn steam_search_respects_admin_overrides_privacy_creator_enrichment_and_cache_warming() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let now = Utc::now();

    // 5101: Admin override
    let override_item = sample_item(5101, "Steam Title 5101", 100, None);
    state.repo.upsert_item(&override_item, false, true).unwrap();
    state
        .repo
        .apply_admin_override(
            WorkshopId(5101),
            "admin",
            l4a_protocol::AdminItemOverrideRequest {
                status: WorkshopItemStatus::Active,
                title: Some("Overridden Title 5101".into()),
                description: None,
                file_url: Some("https://mirror.example.com/5101.vpk".into()),
                preview_url: None,
                dependencies: None,
                reason: Some("Manual fix".into()),
            },
        )
        .unwrap();

    // 5102: Locally tombstoned PrivateOrUnavailable (fresher than Steam mock observation)
    let mut priv_seed = sample_item(5102, "Was Public 5102", 100, None);
    priv_seed.fetched_at = now;
    state.repo.upsert_item(&priv_seed, false, true).unwrap();
    state
        .repo
        .apply_upstream_outcomes(&[WorkshopObservation {
            outcome: WorkshopFetchOutcome::PrivateOrUnavailable {
                workshop_id: WorkshopId(5102),
                source: MetadataSource::SteamKit,
                observed_at: now + chrono::Duration::seconds(60),
                reason: None,
            },
            listed: false,
            consumer_appid: None,
        }])
        .unwrap();

    // 5103: Locally unlisted (is_listed = false)
    let mut unlisted_seed = sample_item(5103, "Unlisted 5103", 100, None);
    unlisted_seed.fetched_at = now + chrono::Duration::seconds(60);
    state
        .repo
        .apply_upstream_outcomes(&[WorkshopObservation {
            outcome: WorkshopFetchOutcome::Found {
                item: unlisted_seed,
            },
            listed: false,
            consumer_appid: None,
        }])
        .unwrap();

    // 5105: Locally cached creator_name
    let mut known_creator = sample_item(5105, "Creator Enrich 5105", 100, None);
    known_creator.creator_name = Some("KnownMapper".into());
    state.repo.upsert_item(&known_creator, false, true).unwrap();

    // 5107: Canonical English item already indexed locally
    let canonical = sample_item(5107, "Canonical English Map", 100, None);
    state.repo.upsert_item(&canonical, false, true).unwrap();

    let mut s5101 = sample_item(5101, "Steam Title 5101", 200, None);
    s5101.fetched_at = now;
    let mut s5102 = sample_item(5102, "Leaked Private 5102", 200, None);
    s5102.fetched_at = now;
    let mut s5103 = sample_item(5103, "Leaked Unlisted 5103", 200, None);
    s5103.fetched_at = now;
    let mut s5104 = sample_item(5104, "Wrong App 5104", 200, None);
    s5104.fetched_at = now;
    let mut s5105 = sample_item(5105, "Creator Enrich 5105", 200, None);
    s5105.creator_name = None;
    s5105.fetched_at = now + chrono::Duration::seconds(10);
    let mut s5106 = sample_item(
        5106,
        "中文新图 5106",
        200,
        Some("https://cdn.steamusercontent.com/ugc/5106.vpk"),
    );
    s5106.fetched_at = now + chrono::Duration::seconds(10);
    let mut s5107 = sample_item(5107, "中文译名地图", 200, None);
    s5107.fetched_at = now + chrono::Duration::seconds(10);

    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("Test"),
            None,
            6,
        ),
        WorkshopQueryPage {
            total: 7,
            next_cursor: None,
            outcomes: vec![
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s5101 }),
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s5102 }),
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s5103 }),
                WorkshopObservation {
                    outcome: WorkshopFetchOutcome::Found { item: s5104 },
                    listed: true,
                    consumer_appid: Some(4000),
                },
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s5105 }),
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s5106 }),
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s5107 }),
            ],
        },
    );

    let app = build_router(state.clone());
    let (status, mode, res) =
        search_with_mode(&app, "/api/v1/items/search?q=Test&lang=zh-CN", vec![]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mode.as_deref(), Some("steam"));

    let ids: Vec<u64> = res.items.iter().map(|i| i.workshop_id.0).collect();
    assert_eq!(ids, vec![5101, 5105, 5106, 5107]);
    assert_eq!(res.items[0].title, "Overridden Title 5101");
    assert_eq!(res.items[0].source, MetadataSource::AdminOverride);
    assert_eq!(res.items[1].creator_name.as_deref(), Some("KnownMapper"));
    assert_eq!(res.items[3].title, "中文译名地图");

    // Wait briefly for async CacheOnly warming of 5106
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while state.repo.get_item(WorkshopId(5106)).unwrap().is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    // Subsequent GET /items/5106 hits SQLite cache even when upstream fails
    upstream.set_fail_fetches(true);
    let (status, bytes) = json_request(&app, "GET", "/api/v1/items/5106", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let cached_5106: WorkshopItemRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        cached_5106.file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/5106.vpk")
    );

    // 5106 was CacheOnly-warmed so it does NOT leak onto public catalog browse; 5107 kept its canonical English title!
    let (_, browse_mode, browse) =
        search_with_mode(&app, "/api/v1/items/search?source=catalog", vec![]).await;
    assert_eq!(browse_mode.as_deref(), Some("catalog"));
    let browse_ids: Vec<u64> = browse.items.iter().map(|i| i.workshop_id.0).collect();
    assert!(!browse_ids.contains(&5106));
    assert_eq!(
        state
            .repo
            .get_item(WorkshopId(5107))
            .unwrap()
            .unwrap()
            .record
            .title,
        "Canonical English Map"
    );
}

#[tokio::test]
async fn steam_search_suppresses_cached_steam_hit_after_newer_restriction_or_removal() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();

    let t0 = Utc::now();
    let mut s9101 = sample_item(
        9101,
        "Restricted Later 9101",
        500,
        Some("https://cdn.steamusercontent.com/ugc/9101.vpk"),
    );
    s9101.fetched_at = t0;
    let mut s9102 = sample_item(
        9102,
        "Removed Later 9102",
        500,
        Some("https://cdn.steamusercontent.com/ugc/9102.vpk"),
    );
    s9102.fetched_at = t0;
    state.repo.upsert_item(&s9102, false, true).unwrap();

    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("Later"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 2,
            next_cursor: None,
            outcomes: vec![
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s9101 }),
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s9102 }),
            ],
        },
    );

    let app = build_router(state.clone());
    let (_, mode1, first) = search_with_mode(&app, "/api/v1/items/search?q=Later", vec![]).await;
    assert_eq!(mode1.as_deref(), Some("steam"));
    assert_eq!(first.items.len(), 2);

    // 9101 becomes negative-cached PrivateOrUnavailable without a SQLite row; 9102 becomes Removed in SQLite.
    let t1 = t0 + chrono::Duration::seconds(30);
    state
        .repo
        .apply_upstream_outcomes(&[
            WorkshopObservation {
                outcome: WorkshopFetchOutcome::PrivateOrUnavailable {
                    workshop_id: WorkshopId(9101),
                    source: MetadataSource::SteamKit,
                    observed_at: t1,
                    reason: None,
                },
                listed: false,
                consumer_appid: None,
            },
            WorkshopObservation {
                outcome: WorkshopFetchOutcome::Removed {
                    workshop_id: WorkshopId(9102),
                    source: MetadataSource::SteamKit,
                    observed_at: t1,
                    reason: None,
                },
                listed: true,
                consumer_appid: None,
            },
        ])
        .unwrap();

    // Cached Steam page must now suppress both items.
    let (_, mode2, second) = search_with_mode(&app, "/api/v1/items/search?q=Later", vec![]).await;
    assert_eq!(mode2.as_deref(), Some("steam"));
    assert!(second.items.is_empty());
    assert_eq!(upstream.recorded_searches().len(), 1);
}

#[tokio::test]
async fn steam_search_persists_confirmed_restrictions_without_cache_warming() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();
    let now = Utc::now();
    for (id, title) in [
        (9401, "Became Unlisted"),
        (9403, "Became Private"),
        (9404, "Still Public"),
    ] {
        let mut item = sample_item(id, title, 100, Some("https://example.test/map.vpk"));
        item.fetched_at = now;
        state.repo.upsert_item(&item, false, true).unwrap();
    }

    let mut steam_unlisted = sample_item(9401, "Became Unlisted", 200, None);
    steam_unlisted.subscriptions = Some(50_000);
    steam_unlisted.fetched_at = now + chrono::Duration::seconds(30);
    let mut steam_public = sample_item(9402, "Public Remaining", 200, None);
    steam_public.subscriptions = Some(10_000);
    let mut stale_unlisted = sample_item(9404, "Still Public", 99, None);
    stale_unlisted.fetched_at = now + chrono::Duration::seconds(30);

    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            None,
            None,
            6,
        ),
        WorkshopQueryPage {
            total: 4,
            next_cursor: None,
            outcomes: vec![
                WorkshopObservation {
                    outcome: WorkshopFetchOutcome::Found {
                        item: steam_unlisted,
                    },
                    listed: false,
                    consumer_appid: Some(550),
                },
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: steam_public }),
                WorkshopObservation::from(WorkshopFetchOutcome::PrivateOrUnavailable {
                    workshop_id: WorkshopId(9403),
                    source: MetadataSource::SteamKit,
                    observed_at: now + chrono::Duration::seconds(30),
                    reason: None,
                }),
                WorkshopObservation {
                    outcome: WorkshopFetchOutcome::Found {
                        item: stale_unlisted,
                    },
                    listed: false,
                    consumer_appid: Some(550),
                },
            ],
        },
    );

    let app = build_router(state.clone());
    let (_, mode, resp) = search_with_mode(
        &app,
        "/api/v1/items/search?sort=subscriptions&lang=zh-CN",
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("steam"));
    assert_eq!(resp.total, 1);
    assert_eq!(
        resp.items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9402]
    );
    assert!(state.repo.get_item(WorkshopId(9402)).unwrap().is_none());
    assert_eq!(
        state
            .repo
            .get_item(WorkshopId(9401))
            .unwrap()
            .unwrap()
            .is_listed,
        Some(false)
    );
    let private = state
        .repo
        .get_item(WorkshopId(9403))
        .unwrap()
        .unwrap()
        .record;
    assert_eq!(private.status, WorkshopItemStatus::PrivateOrUnavailable);
    assert_eq!(private.title, "Workshop #9403");
    assert!(private.file_url.is_none());

    upstream.set_fail_searches(true);
    let (_, mode, fallback) = search_with_mode(&app, "/api/v1/items/search?q=Became", vec![]).await;
    assert_eq!(mode.as_deref(), Some("catalog-fallback"));
    assert_eq!(fallback.total, 0);
    assert_eq!(
        search_result_ids(&app, "q=Became&sort=title").await,
        (0, vec![])
    );
    assert_eq!(
        search_result_ids(&app, "q=Still&sort=title").await,
        (1, vec![9404])
    );
}

#[tokio::test]
async fn steam_search_admin_override_rescues_restricted_items_and_blocks_private_overrides() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    state
        .repo
        .upsert_item(&sample_item(9801, "Old Map 9801", 100, None), false, true)
        .unwrap();
    state
        .repo
        .apply_admin_override(
            WorkshopId(9801),
            "admin",
            l4a_protocol::AdminItemOverrideRequest {
                status: WorkshopItemStatus::Active,
                title: Some("Rescued Override 9801".into()),
                description: None,
                file_url: Some("https://mirror.example.com/9801.vpk".into()),
                preview_url: None,
                dependencies: None,
                reason: Some("Restore removed map".into()),
            },
        )
        .unwrap();

    state
        .repo
        .upsert_item(
            &sample_item(
                9802,
                "Secret Private Override",
                100,
                Some("https://secret.example.com/9802.vpk"),
            ),
            false,
            true,
        )
        .unwrap();
    state
        .repo
        .apply_admin_override(
            WorkshopId(9802),
            "admin",
            l4a_protocol::AdminItemOverrideRequest {
                status: WorkshopItemStatus::PrivateOrUnavailable,
                title: Some("Secret Private Override".into()),
                description: None,
                file_url: Some("https://secret.example.com/9802.vpk".into()),
                preview_url: None,
                dependencies: None,
                reason: Some("Admin hide".into()),
            },
        )
        .unwrap();

    for (q, total) in [("Rescued", 2_u64), ("NativeOverride", 2500)] {
        upstream.insert_search_page(
            steam_req(
                QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
                MATCHING_FILE_TYPE_ITEMS,
                1,
                30,
                Some(q),
                None,
                0,
            ),
            WorkshopQueryPage {
                total,
                next_cursor: None,
                outcomes: vec![
                    WorkshopObservation::from(WorkshopFetchOutcome::Removed {
                        workshop_id: WorkshopId(9801),
                        source: MetadataSource::SteamKit,
                        observed_at: Utc::now() + chrono::Duration::seconds(30),
                        reason: None,
                    }),
                    WorkshopObservation::from(WorkshopFetchOutcome::Found {
                        item: sample_item(9802, "Leaked Steam 9802", 200, None),
                    }),
                ],
            },
        );
    }

    let app = build_router(state);
    for q in ["Rescued", "NativeOverride"] {
        let (_, mode, resp) =
            search_with_mode(&app, &format!("/api/v1/items/search?q={q}"), vec![]).await;
        assert_eq!(mode.as_deref(), Some("steam"));
        assert_eq!(
            resp.items.iter().map(|i| i.workshop_id.0).collect::<Vec<_>>(),
            vec![9801],
            "query {q} should rescue active AdminOverride 9801 and block private AdminOverride 9802"
        );
        assert_eq!(resp.items[0].title, "Rescued Override 9801");
        assert_eq!(resp.items[0].source, MetadataSource::AdminOverride);
    }
}

#[tokio::test]
async fn steam_search_restrictions_preserve_canonical_english_and_skip_inserting_unknown_unlisted()
{
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();

    let now = Utc::now();
    let mut existing = sample_item(9811, "Canonical English Unlisted", 100, None);
    existing.fetched_at = now;
    state.repo.upsert_item(&existing, false, true).unwrap();

    let mut localized_unlisted = sample_item(9811, "中文未列出译名", 200, None);
    localized_unlisted.fetched_at = now + chrono::Duration::seconds(30);
    let mut unknown_unlisted = sample_item(9812, "Never Cached Unlisted", 200, None);
    unknown_unlisted.fetched_at = now + chrono::Duration::seconds(30);

    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("PreserveCanonical"),
            None,
            6,
        ),
        WorkshopQueryPage {
            total: 2,
            next_cursor: None,
            outcomes: vec![
                WorkshopObservation {
                    outcome: WorkshopFetchOutcome::Found {
                        item: localized_unlisted,
                    },
                    listed: false,
                    consumer_appid: Some(550),
                },
                WorkshopObservation {
                    outcome: WorkshopFetchOutcome::Found {
                        item: unknown_unlisted,
                    },
                    listed: false,
                    consumer_appid: Some(550),
                },
            ],
        },
    );

    let app = build_router(state.clone());
    let (_, mode, resp) = search_with_mode(
        &app,
        "/api/v1/items/search?q=PreserveCanonical&lang=zh-CN",
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("steam"));
    assert!(resp.items.is_empty());

    let updated = state.repo.get_item(WorkshopId(9811)).unwrap().unwrap();
    assert_eq!(updated.is_listed, Some(false));
    assert_eq!(updated.record.title, "Canonical English Unlisted");
    assert!(state.repo.get_item(WorkshopId(9812)).unwrap().is_none());
}

#[tokio::test]
async fn unlisted_observations_for_unknown_items_suppress_cached_search_hits_without_blocking_by_id_lookup(
) {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();

    let t0 = Utc::now();
    let mut public_v1 = sample_item(
        9901,
        "Cached Public Hit 9901",
        100,
        Some("https://cdn.steamusercontent.com/ugc/9901_v1.vpk"),
    );
    public_v1.fetched_at = t0;

    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("CachedPublicHit"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: public_v1,
            })],
        },
    );

    let app = build_router(state.clone());
    // 1. Prime the Steam page cache without inserting 9901 into SQLite.
    let (_, mode1, first) =
        search_with_mode(&app, "/api/v1/items/search?q=CachedPublicHit", vec![]).await;
    assert_eq!(mode1.as_deref(), Some("steam"));
    assert_eq!(first.items.len(), 1);
    assert!(state.repo.get_item(WorkshopId(9901)).unwrap().is_none());

    // 2. Another search observes 9901 as unlisted at t1 > t0 (and revision 200).
    let mut unlisted_v2 = sample_item(
        9901,
        "Cached Public Hit 9901",
        200,
        Some("https://cdn.steamusercontent.com/ugc/9901_v2.vpk"),
    );
    unlisted_v2.fetched_at = t0 + chrono::Duration::seconds(30);
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("ObserveUnlisted"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation {
                outcome: WorkshopFetchOutcome::Found {
                    item: unlisted_v2.clone(),
                },
                listed: false,
                consumer_appid: Some(550),
            }],
        },
    );

    let (_, _, second) =
        search_with_mode(&app, "/api/v1/items/search?q=ObserveUnlisted", vec![]).await;
    assert!(second.items.is_empty());
    // Still no SQLite row created for unknown unlisted item:
    assert!(state.repo.get_item(WorkshopId(9901)).unwrap().is_none());

    // 3. Re-querying the cached first page must now suppress 9901 via the search-only marker.
    let (_, mode3, cached_after_unlisted) =
        search_with_mode(&app, "/api/v1/items/search?q=CachedPublicHit", vec![]).await;
    assert_eq!(mode3.as_deref(), Some("steam"));
    assert!(cached_after_unlisted.items.is_empty());
    assert_eq!(upstream.recorded_searches().len(), 2);

    // 4. A newer RPC returning an older Steam revision (v100 < v200) is also suppressed by the marker.
    let mut lagging_public_v1 = sample_item(
        9901,
        "Cached Public Hit 9901",
        100,
        Some("https://cdn.steamusercontent.com/ugc/9901_v1.vpk"),
    );
    lagging_public_v1.fetched_at = t0 + chrono::Duration::seconds(60);
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("LaggingPublic"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: lagging_public_v1,
            })],
        },
    );
    let (_, _, lagging_res) =
        search_with_mode(&app, "/api/v1/items/search?q=LaggingPublic", vec![]).await;
    assert!(lagging_res.items.is_empty());

    // 5. By-ID and batch lookup MUST NOT be blocked by the search-only unlisted marker!
    upstream.insert_outcome(
        WorkshopId(9901),
        WorkshopObservation {
            outcome: WorkshopFetchOutcome::Found { item: unlisted_v2 },
            listed: false,
            consumer_appid: Some(550),
        },
    );
    let (get_status, get_bytes) =
        json_request(&app, "GET", "/api/v1/items/9901", vec![], None).await;
    assert_eq!(get_status, StatusCode::OK);
    let by_id: WorkshopItemRecord = serde_json::from_slice(&get_bytes).unwrap();
    assert_eq!(
        by_id.file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/9901_v2.vpk")
    );
    assert_eq!(upstream.fetch_count(WorkshopId(9901)), 1);
}

#[tokio::test]
async fn overlay_enforces_steam_revision_ordering_before_relisting_unlisted_or_restricted_items() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.cache_ttl_secs = 0)
        .unwrap();

    let t0 = Utc::now();
    let mut unlisted_v200 = sample_item(
        9911,
        "Unlisted V200",
        200,
        Some("https://cdn.steamusercontent.com/ugc/9911_v200.vpk"),
    );
    unlisted_v200.fetched_at = t0;
    state
        .repo
        .apply_upstream_outcomes(&[WorkshopObservation {
            outcome: WorkshopFetchOutcome::Found {
                item: unlisted_v200,
            },
            listed: false,
            consumer_appid: Some(550),
        }])
        .unwrap();

    // A later search RPC (t0 + 60s) returns an older public revision (time_updated = 100 < 200).
    let mut stale_public_v100 = sample_item(9911, "Public V100", 100, None);
    stale_public_v100.fetched_at = t0 + chrono::Duration::seconds(60);
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("RevisionOrder"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: stale_public_v100,
            })],
        },
    );

    let app = build_router(state);
    let (_, _, stale_resp) =
        search_with_mode(&app, "/api/v1/items/search?q=RevisionOrder", vec![]).await;
    assert!(
        stale_resp.items.is_empty(),
        "older Steam revision must not override newer unlisted state"
    );

    // Once Steam returns the current/newer revision (time_updated = 200) as public at t0 + 90s, search exposes it.
    let mut relisted_v200 = sample_item(9911, "Public V200", 200, None);
    relisted_v200.fetched_at = t0 + chrono::Duration::seconds(90);
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("RevisionOrder"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: relisted_v200,
            })],
        },
    );
    let (_, _, fresh_resp) =
        search_with_mode(&app, "/api/v1/items/search?q=RevisionOrder", vec![]).await;
    assert_eq!(fresh_resp.items.len(), 1);
    assert_eq!(fresh_resp.items[0].workshop_id, WorkshopId(9911));
}
