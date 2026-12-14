mod common;

use axum::http::StatusCode;
use chrono::{Duration, Utc};
use common::{
    admin_json, admin_status, found_obs, get_json, get_status, item, item_with, obs, post_json,
    private_obs, sample_item,
    search::{insert_text_page, search_mode},
    steam_app,
};
use l4a_protocol::{
    AdminItemDetailResponse, BatchItemsResponse, MetadataSource, WorkshopDependency,
    WorkshopFetchOutcome, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use l4a_server::{
    config::{CatalogConfig, CatalogConfigStore},
    db::ServerRepo,
    upstream::MockWorkshopUpstream,
    ServerState,
};
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn read_through_ttl_force_refresh_and_stale_fallback_keep_file_url_fresh() {
    let (state, upstream, app) = steam_app();
    let v1 = item_with(1001, "Chernobyl Chapter One", |i| {
        i.time_updated = Some(1000);
        i.file_url = Some("https://cdn.steamusercontent.com/ugc/1001_v1.vpk".into());
        i.dependencies = vec![WorkshopDependency {
            workshop_id: WorkshopId(2001),
            title: None,
            required: true,
        }];
    });
    upstream.insert_item(v1);

    let batch: BatchItemsResponse =
        post_json(&app, "/api/v1/items/batch", json!({ "ids": ["1001"] })).await;
    assert_eq!(batch.items.len(), 1);
    assert_eq!(
        batch.items[0].file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/1001_v1.vpk")
    );
    assert_eq!(
        (
            batch.items[0].previews.len(),
            batch.items[0].dependencies.len(),
            batch.items[0].source
        ),
        (1, 1, MetadataSource::CatalogServer)
    );
    assert_eq!(upstream.fetch_count(WorkshopId(1001)), 1);

    upstream.insert_item(sample_item(
        1001,
        "Chernobyl Chapter One",
        2000,
        Some("https://cdn.steamusercontent.com/ugc/1001_v2.vpk"),
    ));
    let cached: WorkshopItemRecord = get_json(&app, "/api/v1/items/1001").await;
    assert_eq!(
        cached.file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/1001_v1.vpk")
    );
    assert_eq!(upstream.fetch_count(WorkshopId(1001)), 1);

    let refreshed: WorkshopItemRecord = get_json(&app, "/api/v1/items/1001?refresh=true").await;
    assert_eq!(
        (refreshed.file_url.as_deref(), refreshed.time_updated),
        (
            Some("https://cdn.steamusercontent.com/ugc/1001_v2.vpk"),
            Some(2000)
        )
    );
    assert_eq!(upstream.fetch_count(WorkshopId(1001)), 2);
    assert_eq!(
        state.repo.list_revisions(WorkshopId(1001)).unwrap().len(),
        2
    );

    upstream.set_fail_fetches(true);
    let fallback: WorkshopItemRecord = get_json(&app, "/api/v1/items/1001").await;
    assert_eq!(
        fallback.file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/1001_v2.vpk")
    );
}

#[tokio::test]
async fn tombstone_preserves_history_without_polluting_db_and_respects_admin_override() {
    let (state, upstream, app) = steam_app();
    let rec = item_with(3001, "Classic Survival Map", |i| {
        i.time_updated = Some(1500);
        i.file_url = Some("https://cdn.steamusercontent.com/ugc/3001.vpk".into());
        i.dependencies = vec![WorkshopDependency {
            workshop_id: WorkshopId(3002),
            title: Some("Shared Textures".into()),
            required: true,
        }];
    });
    upstream.insert_item(rec);
    assert_eq!(get_status(&app, "/api/v1/items/3001").await, StatusCode::OK);

    upstream.insert_outcome(
        WorkshopId(3001),
        WorkshopFetchOutcome::Removed {
            workshop_id: WorkshopId(3001),
            source: MetadataSource::SteamKit,
            observed_at: Utc::now(),
            reason: Some("Steam CM result=9".into()),
        },
    );

    let detail: AdminItemDetailResponse =
        admin_json(&app, "POST", "/api/v1/admin/items/3001/refresh", None).await;
    assert_eq!(
        (detail.item.status, detail.item.title.as_str()),
        (WorkshopItemStatus::Removed, "Classic Survival Map")
    );
    assert!(detail.item.file_url.is_none() && detail.removed_at.is_some());
    assert_eq!(
        (
            detail.item.previews.len(),
            detail.item.dependencies.len(),
            detail.item.dependencies[0].workshop_id
        ),
        (1, 1, WorkshopId(3002))
    );

    assert_eq!(
        get_status(&app, "/api/v1/items/9999999").await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(state.repo.stats().unwrap().total_items, 1);

    let neg_batch: BatchItemsResponse =
        post_json(&app, "/api/v1/items/batch", json!({ "ids": ["9999999"] })).await;
    assert_eq!(
        (neg_batch.items.len(), neg_batch.items[0].status),
        (1, WorkshopItemStatus::Removed)
    );
    assert_eq!(
        (
            upstream.fetch_count(WorkshopId(9999999)),
            state.repo.stats().unwrap().total_items
        ),
        (1, 1)
    );

    assert_eq!(
        admin_status(
            &app,
            "POST",
            "/api/v1/admin/items/3001/override",
            Some(json!({ "status": "active", "fileUrl": "https://mirror.example.com/archive/3001.vpk", "reason": "Restored via archive mirror" })),
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        admin_status(&app, "POST", "/api/v1/admin/items/3001/refresh", None).await,
        StatusCode::CONFLICT
    );

    let unlocked: AdminItemDetailResponse =
        admin_json(&app, "DELETE", "/api/v1/admin/items/3001/override", None).await;
    assert!(!unlocked.is_admin_override && unlocked.item.status == WorkshopItemStatus::Removed);
}

#[tokio::test]
async fn cancelling_refresh_request_does_not_strand_singleflight() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
    let store = Arc::new(CatalogConfigStore::new(None, CatalogConfig::default()));
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let wid = WorkshopId(8301);
    upstream.insert_item(item(wid.as_u64(), "Refresh item"));
    let state = ServerState::with_components(store, repo.clone(), upstream.clone());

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
    let mut rec = item_with(8451, "Map", |i| {
        i.time_updated = Some(200);
        i.dependencies = [8481, 8471]
            .into_iter()
            .map(|id| WorkshopDependency {
                workshop_id: WorkshopId(id),
                title: None,
                required: true,
            })
            .collect();
    });
    let wid = rec.workshop_id;
    repo.apply_upstream_outcomes(&[found_obs(rec.clone())])
        .unwrap();
    assert_eq!(
        repo.get_item(wid).unwrap().unwrap().record.previews.len(),
        1
    );

    rec.fetched_at += Duration::milliseconds(1);
    repo.apply_upstream_outcomes(&[found_obs(rec.clone())])
        .unwrap();
    assert_eq!(repo.list_revisions(wid).unwrap().len(), 1);

    rec.fetched_at += Duration::milliseconds(1);
    rec.time_updated = Some(300);
    rec.previews.clear();
    repo.apply_upstream_outcomes(&[found_obs(rec)]).unwrap();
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
    let (state, upstream, app) = steam_app();
    state
        .repo
        .upsert_item(&item(8601, "Dependency title"), false, true)
        .unwrap();
    let parent = item_with(8602, "Parent", |i| {
        i.time_updated = Some(200);
        i.dependencies = vec![WorkshopDependency {
            workshop_id: WorkshopId(8601),
            title: None,
            required: true,
        }];
    });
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

    upstream.insert_outcome(WorkshopId(8601), private_obs(8601, Utc::now()));
    state
        .sync
        .resolve_single_item(WorkshopId(8601), true)
        .await
        .unwrap();
    let title: Option<String> = state
        .repo
        .with_transaction(|tx| Ok(tx.query_row("SELECT dep_title FROM workshop_item_dependencies WHERE parent_workshop_id = 8602 AND dep_workshop_id = 8601", [], |r| r.get(0))?))
        .unwrap();
    assert!(title.is_none());

    upstream.insert_item(parent);
    let fetched: WorkshopItemRecord = get_json(&app, "/api/v1/items/8602?refresh=true").await;
    assert_eq!(fetched.dependencies[0].workshop_id, WorkshopId(8601));
    assert!(fetched.dependencies[0].title.is_none());
}

#[tokio::test]
async fn dependency_rename_refreshes_parent_with_unchanged_metadata() {
    let (state, upstream, _) = steam_app();
    let mut dep = item(8611, "Original dependency title");
    state.repo.upsert_item(&dep, false, true).unwrap();
    let parent = item_with(8612, "Parent", |i| {
        i.time_updated = Some(200);
        i.dependencies.push(WorkshopDependency {
            workshop_id: dep.workshop_id,
            title: None,
            required: true,
        });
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
    let (state, upstream, app) = steam_app();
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
    let batch: BatchItemsResponse = post_json(
        &app,
        "/api/v1/items/batch",
        json!({ "ids": ids, "forceRefresh": true }),
    )
    .await;
    assert_eq!(batch.items.len(), 101);
    assert_eq!(
        batch.items[100].file_url.as_deref(),
        Some("https://example.test/cached.vpk")
    );
    assert_eq!(batch.missing_ids, vec![WorkshopId(102)]);
}

#[tokio::test]
async fn batch_keeps_valid_matches_alongside_ids_outside_sqlite_range() {
    let (_state, upstream, app) = steam_app();
    upstream.insert_item(item(42, "Valid uncached map"));
    upstream.insert_item(item(u64::MAX - 1, "Unstorable map"));

    let batch: BatchItemsResponse = post_json(
        &app,
        "/api/v1/items/batch",
        json!({ "ids": [u64::MAX.to_string(), "42".to_string(), (u64::MAX - 1).to_string()] }),
    )
    .await;
    assert_eq!(batch.items.len(), 2);
    assert_eq!(
        (batch.items[0].workshop_id, batch.items[0].title.as_str()),
        (WorkshopId(42), "Valid uncached map")
    );
    assert_eq!(
        (batch.items[1].workshop_id, batch.items[1].status),
        (WorkshopId(u64::MAX), WorkshopItemStatus::Removed)
    );
    assert_eq!(batch.missing_ids, vec![WorkshopId(u64::MAX - 1)]);
}

#[tokio::test]
async fn visibility_only_update_does_not_reset_detail_ttl_for_single_or_batch_lookup() {
    let (state, upstream, app) = steam_app();
    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();

    let expired_at = Utc::now() - Duration::hours(2);
    for id in [9921, 9922] {
        let stale = item_with(id, &format!("Stale Download {id}"), |i| {
            i.file_url = Some(format!("https://cdn.example.test/{id}_expired_v1.vpk"));
            i.fetched_at = expired_at;
        });
        state.repo.upsert_item(&stale, false, true).unwrap();
    }

    let now = Utc::now();
    let unlisted_outcomes = [9921, 9922]
        .into_iter()
        .map(|id| {
            obs(
                item_with(id, &format!("Stale Download {id}"), |i| {
                    i.time_updated = Some(200);
                    i.fetched_at = now;
                }),
                false,
                Some(550),
            )
        })
        .collect();
    insert_text_page(&upstream, "MarkUnlistedOnly", 0, unlisted_outcomes);
    assert!(search_mode(&app, "q=MarkUnlistedOnly")
        .await
        .2
        .items
        .is_empty());

    let meta_9921 = state.repo.get_item(WorkshopId(9921)).unwrap().unwrap();
    assert_eq!(
        (meta_9921.is_listed, meta_9921.last_verified_at),
        (Some(false), expired_at)
    );
    assert!(meta_9921.visibility_verified_at >= now);

    for id in [9921, 9922] {
        upstream.insert_outcome(
            WorkshopId(id),
            obs(
                sample_item(
                    id,
                    &format!("Stale Download {id}"),
                    200,
                    Some(&format!("https://cdn.example.test/{id}_fresh_v2.vpk")),
                ),
                false,
                Some(550),
            ),
        );
    }

    let single: WorkshopItemRecord = get_json(&app, "/api/v1/items/9921").await;
    assert_eq!(
        (
            single.file_url.as_deref(),
            upstream.fetch_count(WorkshopId(9921))
        ),
        (Some("https://cdn.example.test/9921_fresh_v2.vpk"), 1)
    );

    let batch: BatchItemsResponse = post_json(
        &app,
        "/api/v1/items/batch",
        json!({ "ids": ["9922"], "forceRefresh": false }),
    )
    .await;
    assert_eq!(
        (
            batch.items.len(),
            batch.items[0].file_url.as_deref(),
            upstream.fetch_count(WorkshopId(9922))
        ),
        (1, Some("https://cdn.example.test/9922_fresh_v2.vpk"), 1)
    );
}
