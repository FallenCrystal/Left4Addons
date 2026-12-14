mod common;

use axum::http::StatusCode;
use chrono::{Duration, Utc};
use common::{
    admin_json, admin_status, catalog_app, found_obs, get_json, get_status, item, item_with, obs,
    override_req, post_json, private_obs, removed_obs, sample_item,
    search::{assert_cat, assert_q, insert_page, insert_text_page, search_mode, steam_req},
    seed_items, status_of, steam_app,
};
use l4a_protocol::{
    BatchItemsResponse, MetadataSource, SearchResponse, WorkshopId, WorkshopItemRecord,
    WorkshopItemStatus,
};
use l4a_server::upstream::{
    WorkshopQueryPage, MATCHING_FILE_TYPE_ITEMS, QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
    QUERY_TYPE_RANKED_BY_TEXT_SEARCH, QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
};
use serde_json::json;

#[tokio::test]
async fn restricted_details_stay_out_of_public_item_and_search_responses() {
    let (state, upstream, app) = catalog_app();
    state
        .repo
        .upsert_item(&item(8201, "Public title"), false, true)
        .unwrap();

    let private = item_with(8201, "Account only", |i| {
        i.file_url = Some("https://example.test/private".into());
        i.status = WorkshopItemStatus::PrivateOrUnavailable;
    });
    upstream.insert_item(private);
    let fetched: WorkshopItemRecord = get_json(&app, "/api/v1/items/8201?refresh=true").await;
    assert_eq!(
        (fetched.status, fetched.source, fetched.title.as_str()),
        (
            WorkshopItemStatus::PrivateOrUnavailable,
            MetadataSource::CatalogServer,
            "Workshop #8201"
        )
    );
    assert!(fetched.file_url.is_none() && fetched.preview_url.is_none());

    let results: SearchResponse = get_json(&app, "/api/v1/items/search?q=8201").await;
    assert_eq!(results.items.len(), 1);
    assert_eq!(
        (results.items[0].source, results.items[0].title.as_str()),
        (MetadataSource::CatalogServer, "Workshop #8201")
    );

    for leaked in ["Public", "Account"] {
        let res: SearchResponse = get_json(&app, &format!("/api/v1/items/search?q={leaked}")).await;
        assert_eq!(res.total, 0, "scrubbed term {leaked} leaked into search");
    }
}

#[tokio::test]
async fn public_search_keeps_indexed_items_past_ttl_and_excludes_read_through_and_unlisted() {
    let (state, upstream, app) = catalog_app();

    let older_indexed = item_with(8501, "Map indexed earlier", |i| {
        i.fetched_at = Utc::now() - Duration::hours(2);
        i.subscriptions = Some(250_000);
        i.file_url = Some("https://example.test/old.vpk".into());
    });
    let newer_indexed = item_with(8502, "Map indexed recently", |i| {
        i.time_updated = Some(200);
        i.subscriptions = Some(10_000);
    });
    seed_items(&state.repo, &[older_indexed, newer_indexed.clone()]);

    let addon_a = item_with(8504, "Map personal installed A", |i| {
        i.time_updated = Some(350);
        i.file_url = Some("https://example.test/installed_a.vpk".into());
        i.subscriptions = Some(9_000_000);
    });
    let addon_b = item_with(8505, "Map personal installed B", |i| {
        i.time_updated = Some(360);
        i.file_url = Some("https://example.test/installed_b.vpk".into());
        i.subscriptions = Some(8_000_000);
    });
    upstream.insert_item(addon_a.clone());
    upstream.insert_item(addon_b);
    upstream.insert_outcome(
        WorkshopId(8503),
        obs(
            sample_item(
                8503,
                "Map unlisted",
                300,
                Some("https://example.test/unlisted.vpk"),
            ),
            false,
            None,
        ),
    );

    let batch: BatchItemsResponse = post_json(
        &app,
        "/api/v1/items/batch",
        json!({ "ids": ["8504", "8505"] }),
    )
    .await;
    assert_eq!(
        (batch.items.len(), upstream.fetch_count(WorkshopId(8504))),
        (2, 1)
    );
    assert_eq!(get_status(&app, "/api/v1/items/8504").await, StatusCode::OK);
    assert_eq!(upstream.fetch_count(WorkshopId(8504)), 1);

    let unlisted: WorkshopItemRecord = get_json(&app, "/api/v1/items/8503?refresh=true").await;
    assert!(unlisted.file_url.is_some());

    assert_cat(&app, "", &[8501, 8502]).await;
    assert_cat(&app, "q=map", &[8501, 8502]).await;
    assert_cat(&app, "q=personal", &[]).await;

    upstream.insert_item(newer_indexed);
    assert_eq!(
        status_of(
            &app,
            "POST",
            "/api/v1/items/batch",
            vec![],
            Some(json!({ "ids": ["8502"], "forceRefresh": true }))
        )
        .await,
        StatusCode::OK
    );
    assert_cat(&app, "", &[8501, 8502]).await;

    let admin_items: SearchResponse =
        admin_json(&app, "GET", "/api/v1/admin/items/search?q=map", None).await;
    assert_eq!(admin_items.total, 5);

    assert_eq!(
        admin_status(&app, "POST", "/api/v1/admin/items/8505/refresh", None).await,
        StatusCode::OK
    );
    assert_cat(&app, "", &[8501, 8502]).await;

    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![found_obs(WorkshopItemRecord {
                fetched_at: addon_a.fetched_at - Duration::seconds(1),
                ..addon_a
            })],
        },
    );
    assert_eq!(state.sync.run_incremental_once().await.unwrap(), 1);
    assert_cat(&app, "", &[8504, 8501, 8502]).await;

    for id in [8505, 8503] {
        assert_eq!(
            admin_status(
                &app,
                "POST",
                &format!("/api/v1/admin/items/{id}/override"),
                Some(json!({ "status": "active", "title": "Curated map" }))
            )
            .await,
            StatusCode::OK
        );
    }
    assert_cat(&app, "q=curated", &[8505]).await;
}

#[tokio::test]
async fn steam_search_respects_admin_overrides_privacy_creator_enrichment_and_cache_warming() {
    let (state, upstream, app) = steam_app();
    let now = Utc::now();

    seed_items(
        &state.repo,
        &[
            item(5101, "Steam Title 5101"),
            item_with(5102, "Was Public 5102", |i| i.fetched_at = now),
            item_with(5105, "Creator Enrich 5105", |i| {
                i.creator_name = Some("KnownMapper".into())
            }),
            item(5107, "Canonical English Map"),
        ],
    );
    state
        .repo
        .apply_admin_override(
            WorkshopId(5101),
            "admin",
            override_req(
                WorkshopItemStatus::Active,
                Some("Overridden Title 5101"),
                Some("https://mirror.example.com/5101.vpk"),
                Some("Manual fix"),
            ),
        )
        .unwrap();
    state
        .repo
        .apply_upstream_outcomes(&[private_obs(5102, now + Duration::seconds(60))])
        .unwrap();
    state
        .repo
        .apply_upstream_outcomes(&[obs(
            item_with(5103, "Unlisted 5103", |i| {
                i.fetched_at = now + Duration::seconds(60)
            }),
            false,
            None,
        )])
        .unwrap();

    let outcomes = vec![
        found_obs(item_with(5101, "Steam Title 5101", |i| i.fetched_at = now)),
        found_obs(item_with(5102, "Leaked Private 5102", |i| {
            i.fetched_at = now
        })),
        found_obs(item_with(5103, "Leaked Unlisted 5103", |i| {
            i.fetched_at = now
        })),
        obs(
            item_with(5104, "Wrong App 5104", |i| i.fetched_at = now),
            true,
            Some(4000),
        ),
        found_obs(item_with(5105, "Creator Enrich 5105", |i| {
            i.creator_name = None;
            i.fetched_at = now + Duration::seconds(10);
        })),
        found_obs(item_with(5106, "中文新图 5106", |i| {
            i.file_url = Some("https://cdn.steamusercontent.com/ugc/5106.vpk".into());
            i.fetched_at = now + Duration::seconds(10);
        })),
        found_obs(item_with(5107, "中文译名地图", |i| {
            i.fetched_at = now + Duration::seconds(10)
        })),
    ];
    insert_text_page(&upstream, "Test", 6, outcomes);

    let res = assert_q(
        &app,
        "q=Test&lang=zh-CN",
        "steam",
        4,
        &[5101, 5105, 5106, 5107],
    )
    .await;
    assert_eq!(
        (res.items[0].title.as_str(), res.items[0].source),
        ("Overridden Title 5101", MetadataSource::AdminOverride)
    );
    assert_eq!(res.items[1].creator_name.as_deref(), Some("KnownMapper"));
    assert_eq!(res.items[3].title, "中文译名地图");

    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while state.repo.get_item(WorkshopId(5106)).unwrap().is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    upstream.set_fail_fetches(true);
    let cached_5106: WorkshopItemRecord = get_json(&app, "/api/v1/items/5106").await;
    assert_eq!(
        cached_5106.file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/5106.vpk")
    );

    let (_, browse_mode, browse) = search_mode(&app, "source=catalog").await;
    assert_eq!(browse_mode.as_deref(), Some("catalog"));
    assert!(!browse.items.iter().any(|i| i.workshop_id.0 == 5106));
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
    let (state, upstream, app) = steam_app();
    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();

    let t0 = Utc::now();
    let s9101 = item_with(9101, "Restricted Later 9101", |i| {
        i.file_url = Some("https://cdn.steamusercontent.com/ugc/9101.vpk".into());
        i.fetched_at = t0;
    });
    let s9102 = item_with(9102, "Removed Later 9102", |i| {
        i.file_url = Some("https://cdn.steamusercontent.com/ugc/9102.vpk".into());
        i.fetched_at = t0;
    });
    state.repo.upsert_item(&s9102, false, true).unwrap();
    insert_text_page(
        &upstream,
        "Later",
        0,
        vec![found_obs(s9101), found_obs(s9102)],
    );

    assert_eq!(search_mode(&app, "q=Later").await.2.items.len(), 2);

    let t1 = t0 + Duration::seconds(30);
    state
        .repo
        .apply_upstream_outcomes(&[private_obs(9101, t1), removed_obs(9102, t1)])
        .unwrap();

    let (_, mode2, second) = search_mode(&app, "q=Later").await;
    assert_eq!(mode2.as_deref(), Some("steam"));
    assert!(second.items.is_empty());
    assert_eq!(upstream.recorded_searches().len(), 1);
}

#[tokio::test]
async fn steam_search_persists_confirmed_restrictions_without_cache_warming() {
    let (state, upstream, app) = steam_app();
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
        let mut rec = sample_item(id, title, 100, Some("https://example.test/map.vpk"));
        rec.fetched_at = now;
        state.repo.upsert_item(&rec, false, true).unwrap();
    }

    let steam_unlisted = item_with(9401, "Became Unlisted", |i| {
        i.time_updated = Some(200);
        i.subscriptions = Some(50_000);
        i.fetched_at = now + Duration::seconds(30);
    });
    let steam_public = item_with(9402, "Public Remaining", |i| i.subscriptions = Some(10_000));
    let stale_unlisted = item_with(9404, "Still Public", |i| {
        i.time_updated = Some(99);
        i.fetched_at = now + Duration::seconds(30);
    });
    let req = steam_req(
        QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
        MATCHING_FILE_TYPE_ITEMS,
        1,
        30,
        None,
        None,
        6,
    );
    insert_page(
        &upstream,
        req,
        4,
        None,
        vec![
            obs(steam_unlisted, false, Some(550)),
            found_obs(steam_public),
            private_obs(9403, now + Duration::seconds(30)),
            obs(stale_unlisted, false, Some(550)),
        ],
    );

    assert_q(&app, "sort=subscriptions&lang=zh-CN", "steam", 1, &[9402]).await;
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
    assert_eq!(
        (private.status, private.title.as_str()),
        (WorkshopItemStatus::PrivateOrUnavailable, "Workshop #9403")
    );
    assert!(private.file_url.is_none());

    upstream.set_fail_searches(true);
    assert_q(&app, "q=Became", "catalog-fallback", 0, &[]).await;
    assert_cat(&app, "q=Became&sort=title", &[]).await;
    assert_cat(&app, "q=Still&sort=title", &[9404]).await;
}

#[tokio::test]
async fn steam_search_admin_override_rescues_restricted_items_and_blocks_private_overrides() {
    let (state, upstream, app) = steam_app();
    seed_items(
        &state.repo,
        &[
            item(9801, "Old Map 9801"),
            sample_item(
                9802,
                "Secret Private Override",
                100,
                Some("https://secret.example.com/9802.vpk"),
            ),
        ],
    );
    state
        .repo
        .apply_admin_override(
            WorkshopId(9801),
            "admin",
            override_req(
                WorkshopItemStatus::Active,
                Some("Rescued Override 9801"),
                Some("https://mirror.example.com/9801.vpk"),
                Some("Restore removed map"),
            ),
        )
        .unwrap();
    state
        .repo
        .apply_admin_override(
            WorkshopId(9802),
            "admin",
            override_req(
                WorkshopItemStatus::PrivateOrUnavailable,
                Some("Secret Private Override"),
                Some("https://secret.example.com/9802.vpk"),
                Some("Admin hide"),
            ),
        )
        .unwrap();

    for (q, raw_total, expected_total) in
        [("Rescued", 2_u64, 1_u64), ("NativeOverride", 2500, 2500)]
    {
        let req = steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some(q),
            None,
            0,
        );
        insert_page(
            &upstream,
            req,
            raw_total,
            None,
            vec![
                removed_obs(9801, Utc::now() + Duration::seconds(30)),
                found_obs(item(9802, "Leaked Steam 9802")),
            ],
        );
        let resp = assert_q(&app, &format!("q={q}"), "steam", expected_total, &[9801]).await;
        assert_eq!(
            (resp.items[0].title.as_str(), resp.items[0].source),
            ("Rescued Override 9801", MetadataSource::AdminOverride)
        );
    }
}

#[tokio::test]
async fn steam_search_restrictions_preserve_canonical_english_and_skip_inserting_unknown_unlisted()
{
    let (state, upstream, app) = steam_app();
    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();

    let now = Utc::now();
    state
        .repo
        .upsert_item(
            &item_with(9811, "Canonical English Unlisted", |i| i.fetched_at = now),
            false,
            true,
        )
        .unwrap();
    let localized = item_with(9811, "中文未列出译名", |i| {
        i.fetched_at = now + Duration::seconds(30)
    });
    let unknown = item_with(9812, "Never Cached Unlisted", |i| {
        i.fetched_at = now + Duration::seconds(30)
    });
    insert_text_page(
        &upstream,
        "PreserveCanonical",
        6,
        vec![
            obs(localized, false, Some(550)),
            obs(unknown, false, Some(550)),
        ],
    );

    let (_, mode, resp) = search_mode(&app, "q=PreserveCanonical&lang=zh-CN").await;
    assert_eq!(mode.as_deref(), Some("steam"));
    assert!(resp.items.is_empty());

    let updated = state.repo.get_item(WorkshopId(9811)).unwrap().unwrap();
    assert_eq!(
        (updated.is_listed, updated.record.title.as_str()),
        (Some(false), "Canonical English Unlisted")
    );
    assert!(state.repo.get_item(WorkshopId(9812)).unwrap().is_none());
}

#[tokio::test]
async fn unlisted_observations_for_unknown_items_suppress_cached_search_hits_without_blocking_by_id_lookup(
) {
    let (state, upstream, app) = steam_app();
    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();

    let t0 = Utc::now();
    let public_v1 = item_with(9901, "Cached Public Hit 9901", |i| {
        i.file_url = Some("https://cdn.steamusercontent.com/ugc/9901_v1.vpk".into());
        i.fetched_at = t0;
    });
    insert_text_page(&upstream, "CachedPublicHit", 0, vec![found_obs(public_v1)]);
    assert_q(&app, "q=CachedPublicHit", "steam", 1, &[9901]).await;
    assert!(state.repo.get_item(WorkshopId(9901)).unwrap().is_none());

    let unlisted_v2 = item_with(9901, "Cached Public Hit 9901", |i| {
        i.time_updated = Some(200);
        i.file_url = Some("https://cdn.steamusercontent.com/ugc/9901_v2.vpk".into());
        i.fetched_at = t0 + Duration::seconds(30);
    });
    insert_text_page(
        &upstream,
        "ObserveUnlisted",
        0,
        vec![obs(unlisted_v2.clone(), false, Some(550))],
    );
    assert!(search_mode(&app, "q=ObserveUnlisted")
        .await
        .2
        .items
        .is_empty());
    assert!(state.repo.get_item(WorkshopId(9901)).unwrap().is_none());

    let (_, mode3, cached_after) = search_mode(&app, "q=CachedPublicHit").await;
    assert_eq!(mode3.as_deref(), Some("steam"));
    assert!(cached_after.items.is_empty());
    assert_eq!(upstream.recorded_searches().len(), 2);

    let lagging_v1 = item_with(9901, "Cached Public Hit 9901", |i| {
        i.fetched_at = t0 + Duration::seconds(60)
    });
    insert_text_page(&upstream, "LaggingPublic", 0, vec![found_obs(lagging_v1)]);
    assert!(search_mode(&app, "q=LaggingPublic")
        .await
        .2
        .items
        .is_empty());

    upstream.insert_outcome(WorkshopId(9901), obs(unlisted_v2, false, Some(550)));
    let by_id: WorkshopItemRecord = get_json(&app, "/api/v1/items/9901").await;
    assert_eq!(
        by_id.file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/9901_v2.vpk")
    );
    assert_eq!(upstream.fetch_count(WorkshopId(9901)), 1);
}

#[tokio::test]
async fn overlay_enforces_steam_revision_ordering_before_relisting_unlisted_or_restricted_items() {
    let (state, upstream, app) = steam_app();
    state
        .config_store
        .update(|cfg| cfg.search.cache_ttl_secs = 0)
        .unwrap();

    let t0 = Utc::now();
    let unlisted_v200 = item_with(9911, "Unlisted V200", |i| {
        i.time_updated = Some(200);
        i.file_url = Some("https://cdn.steamusercontent.com/ugc/9911_v200.vpk".into());
        i.fetched_at = t0;
    });
    state
        .repo
        .apply_upstream_outcomes(&[obs(unlisted_v200, false, Some(550))])
        .unwrap();

    insert_text_page(
        &upstream,
        "RevisionOrder",
        0,
        vec![found_obs(item_with(9911, "Public V100", |i| {
            i.fetched_at = t0 + Duration::seconds(60)
        }))],
    );
    assert!(
        search_mode(&app, "q=RevisionOrder")
            .await
            .2
            .items
            .is_empty(),
        "older Steam revision must not override newer unlisted state"
    );

    let relisted_v200 = item_with(9911, "Public V200", |i| {
        i.time_updated = Some(200);
        i.fetched_at = t0 + Duration::seconds(90);
    });
    insert_text_page(
        &upstream,
        "RevisionOrder",
        0,
        vec![found_obs(relisted_v200)],
    );
    assert_q(&app, "q=RevisionOrder", "steam", 1, &[9911]).await;
}
