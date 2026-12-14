mod common;

use axum::http::StatusCode;
use chrono::Utc;
use common::{
    json_request, sample_item,
    search::{search_with_mode, steam_req},
};
use l4a_protocol::{
    AdminItemDetailResponse, BatchItemsResponse, MetadataSource, WorkshopDependency,
    WorkshopFetchOutcome, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use l4a_server::{
    build_router,
    config::{CatalogConfig, CatalogConfigStore},
    db::ServerRepo,
    upstream::{
        MockWorkshopUpstream, WorkshopObservation, WorkshopQueryPage, MATCHING_FILE_TYPE_ITEMS,
        QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
    },
    ServerState,
};
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn read_through_ttl_force_refresh_and_stale_fallback_keep_file_url_fresh() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let mut v1 = sample_item(
        1001,
        "Chernobyl Chapter One",
        1000,
        Some("https://cdn.steamusercontent.com/ugc/1001_v1.vpk"),
    );
    v1.dependencies = vec![WorkshopDependency {
        workshop_id: WorkshopId(2001),
        title: None,
        required: true,
    }];
    upstream.insert_item(v1);

    let state = ServerState::in_memory_with_upstream("admin-secret-123", upstream.clone()).unwrap();
    let app = build_router(state.clone());

    // 1. First batch request triggers read-through fetch from SteamKit CM
    let (status, bytes) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(json!({ "ids": ["1001"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let batch: BatchItemsResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(batch.items.len(), 1);
    assert_eq!(
        batch.items[0].file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/1001_v1.vpk")
    );
    assert_eq!(batch.items[0].previews.len(), 1);
    assert_eq!(batch.items[0].dependencies.len(), 1);
    assert_eq!(batch.items[0].source, MetadataSource::CatalogServer);
    assert_eq!(upstream.fetch_count(WorkshopId(1001)), 1);

    // 2. Addon updates on Steam Workshop with a new CDN file_url
    let v2 = sample_item(
        1001,
        "Chernobyl Chapter One",
        2000,
        Some("https://cdn.steamusercontent.com/ugc/1001_v2.vpk"),
    );
    upstream.insert_item(v2);

    // Within TTL without forceRefresh, cached snapshot is served without hitting Steam CM
    let (status, bytes) = json_request(&app, "GET", "/api/v1/items/1001", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let cached_item: WorkshopItemRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        cached_item.file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/1001_v1.vpk")
    );
    assert_eq!(upstream.fetch_count(WorkshopId(1001)), 1);

    // 3. Explicit ?refresh=true refreshes from Steam CM and updates file_url + revision history
    let (status, bytes) =
        json_request(&app, "GET", "/api/v1/items/1001?refresh=true", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let refreshed_item: WorkshopItemRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        refreshed_item.file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/1001_v2.vpk")
    );
    assert_eq!(refreshed_item.time_updated, Some(2000));
    assert_eq!(upstream.fetch_count(WorkshopId(1001)), 2);
    assert_eq!(
        state.repo.list_revisions(WorkshopId(1001)).unwrap().len(),
        2
    );

    // 4. If Steam CM becomes temporarily unreachable, non-forced reads gracefully serve cached data
    upstream.set_fail_fetches(true);
    let (status, bytes) = json_request(&app, "GET", "/api/v1/items/1001", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let fallback_item: WorkshopItemRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        fallback_item.file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/1001_v2.vpk")
    );
}

#[tokio::test]
async fn tombstone_preserves_history_without_polluting_db_and_respects_admin_override() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let mut item = sample_item(
        3001,
        "Classic Survival Map",
        1500,
        Some("https://cdn.steamusercontent.com/ugc/3001.vpk"),
    );
    item.dependencies = vec![WorkshopDependency {
        workshop_id: WorkshopId(3002),
        title: Some("Shared Textures".into()),
        required: true,
    }];
    upstream.insert_item(item);

    let state =
        ServerState::in_memory_with_upstream("strong-admin-pass", upstream.clone()).unwrap();
    let app = build_router(state.clone());

    // Populate #3001 into cache
    let (status, _) = json_request(&app, "GET", "/api/v1/items/3001", vec![], None).await;
    assert_eq!(status, StatusCode::OK);

    // Upstream removes #3001 (result = 9)
    upstream.insert_outcome(
        WorkshopId(3001),
        WorkshopFetchOutcome::Removed {
            workshop_id: WorkshopId(3001),
            source: MetadataSource::SteamKit,
            observed_at: Utc::now(),
            reason: Some("Steam CM result=9".into()),
        },
    );

    // Admin refreshes #3001 -> turns into tombstone preserving title, previews, and dependencies!
    let admin_hdr = vec![("X-Admin-Token", "strong-admin-pass")];
    let (status, bytes) = json_request(
        &app,
        "POST",
        "/api/v1/admin/items/3001/refresh",
        admin_hdr.clone(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let detail: AdminItemDetailResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(detail.item.status, WorkshopItemStatus::Removed);
    assert!(detail.item.file_url.is_none());
    assert!(detail.removed_at.is_some());
    assert_eq!(detail.item.title, "Classic Survival Map");
    assert_eq!(detail.item.previews.len(), 1);
    assert_eq!(detail.item.dependencies.len(), 1);
    assert_eq!(detail.item.dependencies[0].workshop_id, WorkshopId(3002));

    // Querying a never-cached non-existent ID (#9999999) returns 404 on GET and negative-cached Removed on batch without polluting DB
    let (status, _) = json_request(&app, "GET", "/api/v1/items/9999999", vec![], None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(state.repo.stats().unwrap().total_items, 1);

    let (status, bytes) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(json!({ "ids": ["9999999"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let neg_batch: BatchItemsResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(neg_batch.items.len(), 1);
    assert_eq!(neg_batch.items[0].status, WorkshopItemStatus::Removed);
    assert_eq!(upstream.fetch_count(WorkshopId(9999999)), 1);
    assert_eq!(state.repo.stats().unwrap().total_items, 1);

    // Admin overrides #3001 with custom mirror file_url and Active status
    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/admin/items/3001/override",
        admin_hdr.clone(),
        Some(json!({
            "status": "active",
            "fileUrl": "https://mirror.example.com/archive/3001.vpk",
            "reason": "Restored via archive mirror"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Refresh while locked returns 409 Conflict and upstream sync does not overwrite it
    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/admin/items/3001/refresh",
        admin_hdr.clone(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Clearing override unlocks item and re-syncs upstream status
    let (status, bytes) = json_request(
        &app,
        "DELETE",
        "/api/v1/admin/items/3001/override",
        admin_hdr,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let unlocked: AdminItemDetailResponse = serde_json::from_slice(&bytes).unwrap();
    assert!(!unlocked.is_admin_override);
    assert_eq!(unlocked.item.status, WorkshopItemStatus::Removed);
}

#[tokio::test]
async fn cancelling_refresh_request_does_not_strand_singleflight() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
    let store = Arc::new(CatalogConfigStore::new(None, CatalogConfig::default()));
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let wid = WorkshopId(8301);
    upstream.insert_item(sample_item(wid.as_u64(), "Refresh item", 100, None));
    let state = ServerState::with_components(store, repo.clone(), upstream.clone());

    // Hold the writer so the refresh is in flight when its originating request is aborted.
    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let hold_writer = tokio::task::spawn_blocking(move || {
        repo.with_transaction(|_| {
            locked_tx.send(()).unwrap();
            let _ = release_rx.blocking_recv();
            Ok(())
        })
    });
    locked_rx.await.unwrap();
    let sync = state.sync.clone();
    let leader = tokio::spawn(async move { sync.resolve_single_item(wid, false).await });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while upstream.fetch_count(wid) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    leader.abort();
    assert!(leader.await.unwrap_err().is_cancelled());
    release_tx.send(()).unwrap();
    hold_writer.await.unwrap().unwrap();

    let result = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        state.sync.resolve_single_item(wid, true),
    )
    .await
    .unwrap()
    .unwrap()
    .unwrap();
    assert_eq!(result.workshop_id, wid);
}

#[test]
fn empty_steam_gallery_replaces_cached_previews_and_dependency_order_is_ignored() {
    let repo = ServerRepo::open_in_memory().unwrap();
    let mut item = sample_item(8451, "Map", 200, None);
    item.dependencies = [8481, 8471]
        .into_iter()
        .map(|id| WorkshopDependency {
            workshop_id: WorkshopId(id),
            title: None,
            required: true,
        })
        .collect();
    let wid = item.workshop_id;
    let observation = |item| WorkshopObservation::from(WorkshopFetchOutcome::Found { item });
    repo.apply_upstream_outcomes(&[observation(item.clone())])
        .unwrap();
    assert_eq!(
        repo.get_item(wid).unwrap().unwrap().record.previews.len(),
        1
    );

    item.fetched_at += chrono::Duration::milliseconds(1);
    repo.apply_upstream_outcomes(&[observation(item.clone())])
        .unwrap();
    assert_eq!(repo.list_revisions(wid).unwrap().len(), 1);

    item.fetched_at += chrono::Duration::milliseconds(1);
    item.time_updated = Some(300);
    item.previews.clear();
    repo.apply_upstream_outcomes(&[observation(item)]).unwrap();
    assert!(repo
        .get_item(wid)
        .unwrap()
        .unwrap()
        .record
        .previews
        .is_empty());
    assert_eq!(repo.list_revisions(wid).unwrap().len(), 2);
}

#[tokio::test]
async fn private_dependency_titles_are_removed_from_public_parents() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let app = build_router(state.clone());
    state
        .repo
        .upsert_item(
            &sample_item(8601, "Dependency title", 100, None),
            false,
            true,
        )
        .unwrap();
    let mut parent = sample_item(8602, "Parent", 200, None);
    parent.dependencies = vec![WorkshopDependency {
        workshop_id: WorkshopId(8601),
        title: None,
        required: true,
    }];
    state.repo.upsert_item(&parent, false, true).unwrap();
    assert_eq!(
        state
            .repo
            .get_item(WorkshopId(8602))
            .unwrap()
            .unwrap()
            .record
            .dependencies[0]
            .title
            .as_deref(),
        Some("Dependency title")
    );

    upstream.insert_outcome(
        WorkshopId(8601),
        WorkshopFetchOutcome::PrivateOrUnavailable {
            workshop_id: WorkshopId(8601),
            source: MetadataSource::SteamKit,
            observed_at: Utc::now(),
            reason: None,
        },
    );
    state
        .sync
        .resolve_single_item(WorkshopId(8601), true)
        .await
        .unwrap();
    let title: Option<String> = state.repo.with_transaction(|tx| Ok(tx.query_row(
        "SELECT dep_title FROM workshop_item_dependencies WHERE parent_workshop_id = 8602 AND dep_workshop_id = 8601",
        [], |row| row.get(0),
    )?)).unwrap();
    assert!(title.is_none());

    upstream.insert_item(parent);
    let (status, data) =
        json_request(&app, "GET", "/api/v1/items/8602?refresh=true", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let item: WorkshopItemRecord = serde_json::from_slice(&data).unwrap();
    assert_eq!(item.dependencies[0].workshop_id, WorkshopId(8601));
    assert!(item.dependencies[0].title.is_none());
}

#[tokio::test]
async fn dependency_rename_refreshes_parent_with_unchanged_metadata() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state = ServerState::in_memory_with_upstream("admin-password", upstream.clone()).unwrap();
    let mut dep = sample_item(8611, "Original dependency title", 100, None);
    state.repo.upsert_item(&dep, false, true).unwrap();
    let mut parent = sample_item(8612, "Parent", 200, None);
    parent.dependencies.push(WorkshopDependency {
        workshop_id: dep.workshop_id,
        title: None,
        required: true,
    });
    state.repo.upsert_item(&parent, false, true).unwrap();
    let parent_id = parent.workshop_id;
    upstream.insert_item(parent);

    dep.title = "Renamed dependency".into();
    dep.time_updated = Some(101);
    upstream.insert_item(dep.clone());
    state
        .sync
        .resolve_single_item(dep.workshop_id, true)
        .await
        .unwrap();

    let refreshed = state
        .sync
        .resolve_single_item(parent_id, true)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        refreshed.dependencies[0].title.as_deref(),
        Some(dep.title.as_str())
    );
    assert_eq!(state.repo.list_revisions(parent_id).unwrap().len(), 1);
}

#[tokio::test]
async fn batch_keeps_successful_chunks_and_falls_back_only_for_failed_ids() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let app = build_router(state.clone());
    for id in 1..=100 {
        upstream.insert_item(sample_item(id, "Fetched map", 200, None));
    }
    state
        .repo
        .upsert_item(
            &sample_item(
                101,
                "Cached map",
                100,
                Some("https://example.test/cached.vpk"),
            ),
            false,
            true,
        )
        .unwrap();
    upstream.fail_details_containing(WorkshopId(102));
    let ids: Vec<_> = (1..=102).map(|id| id.to_string()).collect();
    let (status, data) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(json!({ "ids": ids, "forceRefresh": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let batch: BatchItemsResponse = serde_json::from_slice(&data).unwrap();
    assert_eq!(batch.items.len(), 101);
    assert_eq!(
        batch.items[100].file_url.as_deref(),
        Some("https://example.test/cached.vpk")
    );
    assert_eq!(batch.missing_ids, vec![WorkshopId(102)]);
}

#[tokio::test]
async fn batch_keeps_valid_matches_alongside_ids_outside_sqlite_range() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    upstream.insert_item(sample_item(42, "Valid uncached map", 100, None));
    upstream.insert_item(sample_item(u64::MAX - 1, "Unstorable map", 100, None));
    let app = build_router(state);

    let (status, data) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(
            json!({ "ids": [u64::MAX.to_string(), "42".to_string(), (u64::MAX - 1).to_string()] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let batch: BatchItemsResponse = serde_json::from_slice(&data).unwrap();
    assert_eq!(batch.items.len(), 2);
    assert_eq!(batch.items[0].workshop_id, WorkshopId(42));
    assert_eq!(batch.items[0].title, "Valid uncached map");
    assert_eq!(batch.items[1].workshop_id, WorkshopId(u64::MAX));
    assert_eq!(batch.items[1].status, WorkshopItemStatus::Removed);
    assert_eq!(batch.missing_ids, vec![WorkshopId(u64::MAX - 1)]);
}

#[tokio::test]
async fn visibility_only_update_does_not_reset_detail_ttl_for_single_or_batch_lookup() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();

    let expired_at = Utc::now() - chrono::Duration::hours(2);
    for id in [9921, 9922] {
        let mut stale_cached = sample_item(
            id,
            &format!("Stale Download {id}"),
            100,
            Some(&format!("https://cdn.example.test/{id}_expired_v1.vpk")),
        );
        stale_cached.fetched_at = expired_at;
        state.repo.upsert_item(&stale_cached, false, true).unwrap();
    }

    // Search marks both 9921 and 9922 unlisted right now without refreshing their details.
    let now = Utc::now();
    let unlisted_search_outcomes: Vec<_> = [9921, 9922]
        .into_iter()
        .map(|id| {
            let mut obs_item = sample_item(id, &format!("Stale Download {id}"), 200, None);
            obs_item.fetched_at = now;
            WorkshopObservation {
                outcome: WorkshopFetchOutcome::Found { item: obs_item },
                listed: false,
                consumer_appid: Some(550),
            }
        })
        .collect();
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("MarkUnlistedOnly"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 2,
            next_cursor: None,
            outcomes: unlisted_search_outcomes,
        },
    );

    let app = build_router(state.clone());
    let (_, _, search_resp) =
        search_with_mode(&app, "/api/v1/items/search?q=MarkUnlistedOnly", vec![]).await;
    assert!(search_resp.items.is_empty());

    let meta_9921 = state.repo.get_item(WorkshopId(9921)).unwrap().unwrap();
    assert_eq!(meta_9921.is_listed, Some(false));
    assert_eq!(meta_9921.last_verified_at, expired_at);
    assert!(meta_9921.visibility_verified_at >= now);

    // Upstream holds fresh download URLs for both unlisted items.
    for id in [9921, 9922] {
        upstream.insert_outcome(
            WorkshopId(id),
            WorkshopObservation {
                outcome: WorkshopFetchOutcome::Found {
                    item: sample_item(
                        id,
                        &format!("Stale Download {id}"),
                        200,
                        Some(&format!("https://cdn.example.test/{id}_fresh_v2.vpk")),
                    ),
                },
                listed: false,
                consumer_appid: Some(550),
            },
        );
    }

    // Single by-ID lookup sees expired detail TTL and calls GetDetails immediately!
    let (status_single, bytes_single) =
        json_request(&app, "GET", "/api/v1/items/9921", vec![], None).await;
    assert_eq!(status_single, StatusCode::OK);
    let single_item: WorkshopItemRecord = serde_json::from_slice(&bytes_single).unwrap();
    assert_eq!(
        single_item.file_url.as_deref(),
        Some("https://cdn.example.test/9921_fresh_v2.vpk")
    );
    assert_eq!(upstream.fetch_count(WorkshopId(9921)), 1);

    // Batch lookup also sees expired detail TTL and calls GetDetails immediately!
    let (status_batch, bytes_batch) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(json!({ "ids": ["9922"], "forceRefresh": false })),
    )
    .await;
    assert_eq!(status_batch, StatusCode::OK);
    let batch_resp: BatchItemsResponse = serde_json::from_slice(&bytes_batch).unwrap();
    assert_eq!(batch_resp.items.len(), 1);
    assert_eq!(
        batch_resp.items[0].file_url.as_deref(),
        Some("https://cdn.example.test/9922_fresh_v2.vpk")
    );
    assert_eq!(upstream.fetch_count(WorkshopId(9922)), 1);
}
