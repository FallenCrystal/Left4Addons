mod common;

use axum::http::{header, StatusCode};
use chrono::Utc;
use common::{
    json_request, raw_request, sample_item,
    search::{insert_steam_search_results, search_result_ids, search_with_mode, steam_req},
};
use l4a_protocol::{
    MetadataSource, SearchResponse, WorkshopFetchOutcome, WorkshopFileType, WorkshopId,
    WorkshopItemStatus,
};
use l4a_server::{
    build_router,
    upstream::{
        MockWorkshopUpstream, SteamSearchRequest, SteamSearchTarget, WorkshopObservation,
        WorkshopQueryPage, MATCHING_FILE_TYPE_COLLECTIONS, MATCHING_FILE_TYPE_ITEMS,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE, QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        QUERY_TYPE_RANKED_BY_TEXT_SEARCH, QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
        QUERY_TYPE_RANKED_BY_TREND,
    },
    ServerState,
};
use std::sync::Arc;

#[tokio::test]
async fn steam_and_catalog_sources_paginate_independently_without_hybrid_merging() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    // Local DB has description noise for "Early Days", a Chinese map for pinyin, and a camelCase map.
    let mut noise = sample_item(
        3832010631,
        "L4D2 - Custom Campaigns: Extended Subtitles",
        100,
        None,
    );
    noise.description = Some("Supported: Prague • Early Days • Hell Ride".into());
    noise.subscriptions = Some(84);
    state.repo.upsert_item(&noise, false, true).unwrap();

    let mut gz = sample_item(2396847377, "广州增城 （Zengcheng）Lv8.06", 200, None);
    gz.creator_name = Some("长远的梦".into());
    gz.subscriptions = Some(1_577_877);
    state.repo.upsert_item(&gz, false, true).unwrap();

    let mut day_break = sample_item(2750097524, "Day Break v2", 300, None);
    day_break.subscriptions = Some(36_450);
    state.repo.upsert_item(&day_break, false, true).unwrap();

    // The six Steam matches span two response pages of size 4.
    let early_part = |id: u64, title: &str, subs: u64| {
        let mut item = sample_item(
            id,
            title,
            500,
            Some(&format!("https://cdn.steamusercontent.com/ugc/{id}.vpk")),
        );
        item.subscriptions = Some(subs);
        WorkshopObservation::from(WorkshopFetchOutcome::Found { item })
    };
    insert_steam_search_results(
        &upstream,
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            4,
            Some("Early Days"),
            None,
            0,
        ),
        &[
            early_part(3560883926, "Early Days PART 1/6", 46_600),
            early_part(3561257025, "Early Days PART 6/6", 45_852),
            early_part(3560889923, "Early Days PART 5/6", 45_852),
            early_part(3560888138, "Early Days PART 4/6", 45_874),
            early_part(3560886975, "Early Days PART 3/6", 45_909),
            early_part(3560886114, "Early Days PART 2/6", 45_927),
        ],
    );

    // For "guangzhou", Steam only has 3 hits while local catalog has 广州增城 (pinyin).
    let weak_steam = |id: u64, title: &str| {
        let mut item = sample_item(id, title, 400, None);
        item.description = Some("Map set near guangzhou".into());
        WorkshopObservation::from(WorkshopFetchOutcome::Found { item })
    };
    insert_steam_search_results(
        &upstream,
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            2,
            Some("guangzhou"),
            None,
            0,
        ),
        &[
            weak_steam(7001, "Weak Map A"),
            weak_steam(7002, "Weak Map B"),
            weak_steam(7003, "Weak Map C"),
        ],
    );

    let app = build_router(state);

    // 1. Default source (steam) returns pure Steam pages without appending local description noise.
    let (status, mode, p1) = search_with_mode(
        &app,
        "/api/v1/items/search?q=Early%20Days&page=1&pageSize=4",
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mode.as_deref(), Some("steam"));
    assert_eq!(p1.total, 6);
    assert_eq!(
        p1.items.iter().map(|i| i.workshop_id.0).collect::<Vec<_>>(),
        vec![3560883926, 3561257025, 3560889923, 3560888138]
    );

    let (status, mode, p2) = search_with_mode(
        &app,
        "/api/v1/items/search?q=Early%20Days&page=2&pageSize=4",
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mode.as_deref(), Some("steam"));
    assert_eq!(p2.total, 6);
    assert_eq!(
        p2.items.iter().map(|i| i.workshop_id.0).collect::<Vec<_>>(),
        vec![3560886975, 3560886114]
    );

    // 2. Steam source does NOT promote local pinyin hits; explicit source=catalog finds local pinyin hits.
    let (_, mode, gz_p1) = search_with_mode(
        &app,
        "/api/v1/items/search?q=guangzhou&page=1&pageSize=2",
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("steam"));
    assert_eq!(gz_p1.total, 3);
    assert_eq!(
        gz_p1
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![7001, 7002]
    );

    let steam_calls_before_catalog = upstream.recorded_searches().len();
    let (_, cat_mode, gz_cat) = search_with_mode(
        &app,
        "/api/v1/items/search?q=guangzhou&source=catalog",
        vec![],
    )
    .await;
    assert_eq!(cat_mode.as_deref(), Some("catalog"));
    assert_eq!(gz_cat.total, 1);
    assert_eq!(gz_cat.items[0].workshop_id, WorkshopId(2396847377));
    assert_eq!(
        upstream.recorded_searches().len(),
        steam_calls_before_catalog
    );

    // 3. Spaceless compound query matches in source=catalog (camelCase/FTS5), while source=steam returns pure Steam (0 hits).
    let (_, db_cat_mode, db_cat) = search_with_mode(
        &app,
        "/api/v1/items/search?q=DayBreak&searchSource=CATALOG",
        vec![],
    )
    .await;
    assert_eq!(db_cat_mode.as_deref(), Some("catalog"));
    assert_eq!(db_cat.total, 1);
    assert_eq!(db_cat.items[0].workshop_id, WorkshopId(2750097524));

    let (_, db_steam_mode, db_steam) =
        search_with_mode(&app, "/api/v1/items/search?q=DayBreak&source=steam", vec![]).await;
    assert_eq!(db_steam_mode.as_deref(), Some("steam"));
    assert_eq!(db_steam.total, 0);
    assert!(db_steam.items.is_empty());
}

#[tokio::test]
async fn search_propagates_language_target_filetype_sorts_and_explicit_source_rules() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    let mut local_popular = sample_item(9501, "Local Top Map", 1000, None);
    local_popular.subscriptions = Some(100_000);
    local_popular.time_created = Some(500);
    state.repo.upsert_item(&local_popular, false, true).unwrap();

    let mut local_mid = sample_item(9502, "Alpha Local Map", 3000, None);
    local_mid.subscriptions = Some(20_000);
    local_mid.time_created = Some(3000);
    state.repo.upsert_item(&local_mid, false, true).unwrap();

    let mut local_removed = sample_item(9503, "Removed Local Map", 500, None);
    local_removed.status = WorkshopItemStatus::Removed;
    local_removed.time_created = Some(400);
    state.repo.upsert_item(&local_removed, false, true).unwrap();

    let mut steam_high = sample_item(9601, "Steam Popular Map", 2000, None);
    steam_high.subscriptions = Some(50_000);
    steam_high.time_created = Some(2000);
    let mut steam_low = sample_item(9602, "Steam Newer Map", 4000, None);
    steam_low.subscriptions = Some(10_000);
    steam_low.time_created = Some(4000);

    for (sort_qt, order) in [
        (
            QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
            vec![steam_high.clone(), steam_low.clone()],
        ),
        (
            QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
            vec![steam_low.clone(), steam_high.clone()],
        ),
        (
            QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
            vec![steam_low.clone(), steam_high.clone()],
        ),
    ] {
        upstream.insert_search_page(
            steam_req(sort_qt, MATCHING_FILE_TYPE_ITEMS, 1, 10, None, None, 0),
            WorkshopQueryPage {
                total: 2,
                next_cursor: None,
                outcomes: order
                    .into_iter()
                    .map(|item| WorkshopObservation::from(WorkshopFetchOutcome::Found { item }))
                    .collect(),
            },
        );
    }

    let app = build_router(state);

    // Language mapping: ?lang=zh-CN -> 6, ?lang=en -> 0, Accept-Language: zh-TW -> 7
    let _ = search_with_mode(
        &app,
        "/api/v1/items/search?q=Early%20Days&lang=zh-CN",
        vec![],
    )
    .await;
    let _ = search_with_mode(
        &app,
        "/api/v1/items/search?q=Early%20Days&lang=en",
        vec![("Accept-Language", "zh-CN,zh;q=0.9")],
    )
    .await;
    let _ = search_with_mode(
        &app,
        "/api/v1/items/search?q=Early%20Days",
        vec![
            ("Accept-Language", "en-US;q=0.4"),
            ("Accept-Language", "zh-TW;q=0.9"),
        ],
    )
    .await;
    let _ = search_with_mode(
        &app,
        "/api/v1/items/search?q=Early%20Days&searchTarget=title&fileType=collection&sort=trend",
        vec![],
    )
    .await;

    let recorded = upstream.recorded_searches();
    assert_eq!(recorded[0].language, 6);
    assert_eq!(recorded[1].language, 0);
    assert_eq!(recorded[2].language, 7);
    assert_eq!(recorded[3].query_type, QUERY_TYPE_RANKED_BY_TREND);
    assert_eq!(recorded[3].days, Some(7));
    assert_eq!(recorded[3].file_type, MATCHING_FILE_TYPE_COLLECTIONS);
    assert_eq!(
        recorded[3].search_text_target,
        Some(SteamSearchTarget::Title)
    );

    // Steam sorts return pure Steam items (no local items merged in)
    let (_, mode, subs) = search_with_mode(
        &app,
        "/api/v1/items/search?sort=subscriptions&pageSize=10",
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("steam"));
    assert_eq!(
        subs.items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9601, 9602]
    );

    let (_, _, upd) = search_with_mode(
        &app,
        "/api/v1/items/search?sort=updated&pageSize=10",
        vec![],
    )
    .await;
    assert_eq!(
        upd.items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9602, 9601]
    );

    let (_, _, newest) =
        search_with_mode(&app, "/api/v1/items/search?sort=newest&pageSize=10", vec![]).await;
    assert_eq!(
        newest
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9602, 9601]
    );

    // Explicit source=catalog returns pure local items without calling upstream
    let count_before = upstream.recorded_searches().len();
    let (_, cat_mode, cat_subs) = search_with_mode(
        &app,
        "/api/v1/items/search?source=catalog&sort=subscriptions&pageSize=10",
        vec![],
    )
    .await;
    assert_eq!(cat_mode.as_deref(), Some("catalog"));
    assert_eq!(
        cat_subs
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9501, 9502, 9503]
    );

    // Default (omitted source) routes local-only sorts/status to catalog without calling upstream
    for uri in [
        "/api/v1/items/search?sort=title",
        "/api/v1/items/search?sort=updated_asc",
        "/api/v1/items/search?status=removed",
    ] {
        let (status, mode, _) = search_with_mode(&app, uri, vec![]).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(mode.as_deref(), Some("catalog"), "{uri}");
    }

    // Explicit incompatible source/sort/status combinations and invalid source values return 400 Bad Request
    for bad_uri in [
        "/api/v1/items/search?source=steam&sort=title",
        "/api/v1/items/search?source=steam&sort=updated_asc",
        "/api/v1/items/search?source=steam&status=removed",
        "/api/v1/items/search?source=catalog&sort=trend",
        "/api/v1/items/search?source=catalog&sort=toprated",
        "/api/v1/items/search?source=hybrid",
    ] {
        let (status, _) = json_request(&app, "GET", bad_uri, vec![], None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad_uri}");
    }

    let (status, bytes) = json_request(
        &app,
        "GET",
        "/api/v1/admin/items/search?q=Local",
        vec![("X-Admin-Token", "test-admin-password")],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let admin_res: SearchResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(admin_res.total, 3);
    assert_eq!(upstream.recorded_searches().len(), count_before);
}

#[tokio::test]
async fn search_direct_url_long_id_fallback_strict_steam_timeout_and_cache_dedup() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.steam_timeout_ms = 500)
        .unwrap();

    let local_fallback_item = sample_item(6200, "Local Survival Map", 100, None);
    state
        .repo
        .upsert_item(&local_fallback_item, false, true)
        .unwrap();

    let s6101 = sample_item(
        6101,
        "Direct URL Map",
        200,
        Some("https://cdn.steamusercontent.com/ugc/6101.vpk"),
    );
    upstream.insert_item(s6101);
    upstream.insert_outcome(
        WorkshopId(6102),
        WorkshopObservation {
            outcome: WorkshopFetchOutcome::Found {
                item: sample_item(6102, "Wrong App Map", 200, None),
            },
            listed: true,
            consumer_appid: Some(4000),
        },
    );
    state
        .repo
        .apply_upstream_outcomes(&[WorkshopObservation {
            outcome: WorkshopFetchOutcome::PrivateOrUnavailable {
                workshop_id: WorkshopId(6103),
                source: MetadataSource::SteamKit,
                observed_at: Utc::now(),
                reason: None,
            },
            listed: false,
            consumer_appid: None,
        }])
        .unwrap();
    let s610400 = sample_item(610400, "Long Numeric Match", 300, None);
    upstream.insert_item(s610400);

    let s_local_text = sample_item(6201, "Steam Survival Match", 400, None);
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("Survival"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: s_local_text,
            })],
        },
    );

    let app = build_router(state.clone());

    // 1. Direct URL lookup via fetch_details
    let (_, mode, url_res) = search_with_mode(
        &app,
        "/api/v1/items/search?q=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D6101",
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("steam"));
    assert_eq!(url_res.total, 1);
    assert_eq!(url_res.items[0].workshop_id, WorkshopId(6101));

    // Wrong consumer_appid and locally blocked PrivateOrUnavailable return 0 items
    let (_, _, wrong_app) = search_with_mode(
        &app,
        "/api/v1/items/search?q=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D6102",
        vec![],
    )
    .await;
    assert_eq!(wrong_app.total, 0);

    let (_, _, blocked_priv) = search_with_mode(
        &app,
        "/api/v1/items/search?q=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D6103",
        vec![],
    )
    .await;
    assert_eq!(blocked_priv.total, 0);
    assert_eq!(upstream.fetch_count(WorkshopId(6103)), 0);

    // 2. 6+ digit ID lookup prepends exact hit on page 1
    let (_, mode, num_res) = search_with_mode(&app, "/api/v1/items/search?q=610400", vec![]).await;
    assert_eq!(mode.as_deref(), Some("steam"));
    assert_eq!(num_res.total, 1);
    assert_eq!(num_res.items[0].workshop_id, WorkshopId(610400));

    // 3. Repeated identical search hits in-memory cache (1 Steam RPC, pure Steam item without local merge)
    let before = upstream.recorded_searches().len();
    let (_, mode1, r1) = search_with_mode(&app, "/api/v1/items/search?q=Survival", vec![]).await;
    let (_, mode2, r2) = search_with_mode(&app, "/api/v1/items/search?q=Survival", vec![]).await;
    assert_eq!(mode1.as_deref(), Some("steam"));
    assert_eq!(mode2.as_deref(), Some("steam"));
    assert_eq!(r1.items.len(), 1);
    assert_eq!(r1.items[0].workshop_id, WorkshopId(6201));
    assert_eq!(r2.items.len(), 1);
    assert_eq!(upstream.recorded_searches().len() - before, 1);

    // 4. Steam search failure: default source falls back gracefully, explicit source=steam returns 503
    upstream.set_fail_searches(true);
    let (status, mode, fb) = search_with_mode(&app, "/api/v1/items/search?q=Local", vec![]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mode.as_deref(), Some("catalog-fallback"));
    assert_eq!(fb.total, 1);
    assert_eq!(fb.items[0].workshop_id, WorkshopId(6200));

    let (strict_status, _) = json_request(
        &app,
        "GET",
        "/api/v1/items/search?q=Local&source=steam",
        vec![],
        None,
    )
    .await;
    assert_eq!(strict_status, StatusCode::SERVICE_UNAVAILABLE);

    // 5. Steam search timeout: default source falls back gracefully, explicit source=steam returns 503
    upstream.set_fail_searches(false);
    upstream.set_search_delay(Some(std::time::Duration::from_millis(800)));
    let (status, mode, to_fb) =
        search_with_mode(&app, "/api/v1/items/search?q=Local", vec![]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mode.as_deref(), Some("catalog-fallback"));
    assert_eq!(to_fb.total, 1);
    assert_eq!(to_fb.items[0].workshop_id, WorkshopId(6200));

    let (strict_to_status, _) = json_request(
        &app,
        "GET",
        "/api/v1/items/search?q=Local&source=steam",
        vec![],
        None,
    )
    .await;
    assert_eq!(strict_to_status, StatusCode::SERVICE_UNAVAILABLE);

    // 6. Changing config default_source to catalog makes omitted source purely local, while explicit source=steam still queries Steam
    upstream.set_search_delay(None);
    state
        .config_store
        .update(|cfg| cfg.search.default_source = l4a_protocol::SearchSource::Catalog)
        .unwrap();
    let count_before_cat_default = upstream.recorded_searches().len();
    let (status, mode, cat_default) =
        search_with_mode(&app, "/api/v1/items/search?q=Survival", vec![]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mode.as_deref(), Some("catalog"));
    assert_eq!(cat_default.items[0].workshop_id, WorkshopId(6200));
    assert_eq!(upstream.recorded_searches().len(), count_before_cat_default);

    let (status, mode, steam_override) =
        search_with_mode(&app, "/api/v1/items/search?q=Survival&source=steam", vec![]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mode.as_deref(), Some("steam"));
    assert_eq!(steam_override.items[0].workshop_id, WorkshopId(6201));
}

#[tokio::test]
async fn exact_search_checks_the_consumer_app_of_public_detail_cache_rows() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    for (id, app_id) in [(610201, 4000), (610202, 550), (610203, 4000)] {
        let item = sample_item(id, "A public result", 100, None);
        if id == 610203 {
            // Older caches have confirmed listing visibility without recording the app.
            state
                .repo
                .apply_upstream_outcomes_with_policy(
                    &[WorkshopFetchOutcome::Found { item: item.clone() }.into()],
                    l4a_server::db::CatalogIndexPolicy::CacheOnly,
                )
                .unwrap();
        }
        upstream.insert_outcome(
            WorkshopId(id),
            WorkshopObservation {
                outcome: WorkshopFetchOutcome::Found { item },
                listed: true,
                consumer_appid: Some(app_id),
            },
        );
    }
    let app = build_router(state);
    for id in [610201, 610202] {
        let (status, _) =
            json_request(&app, "GET", &format!("/api/v1/items/{id}"), vec![], None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(upstream.fetch_count(WorkshopId(id)), 1);
    }
    for (id, expected) in [(610201, vec![]), (610202, vec![610202]), (610203, vec![])] {
        let query = format!("q=steam%3A%2F%2Furl%2FCommunityFilePage%2F{id}");
        assert_eq!(
            search_result_ids(&app, &query).await,
            (expected.len() as u64, expected)
        );
        assert_eq!(upstream.fetch_count(WorkshopId(id)), 1);
    }
}

#[tokio::test]
async fn steam_search_uses_single_page_native_paging() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let mut local = sample_item(9199, "Broad Local Map", 100, None);
    local.subscriptions = Some(90_000);
    state.repo.upsert_item(&local, false, true).unwrap();

    for (page, id) in [(1, 9201), (13, 9213)] {
        upstream.insert_search_page(
            steam_req(
                QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
                MATCHING_FILE_TYPE_ITEMS,
                page,
                1,
                Some("Broad"),
                None,
                0,
            ),
            WorkshopQueryPage {
                total: 801,
                next_cursor: None,
                outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                    item: sample_item(id, &format!("Steam Map {id}"), 200, None),
                })],
            },
        );
    }

    let app = build_router(state);
    for (page, id) in [(1, 9201), (13, 9213)] {
        let (status, mode, resp) = search_with_mode(
            &app,
            &format!("/api/v1/items/search?q=Broad&page={page}&pageSize=1"),
            vec![],
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(mode.as_deref(), Some("steam"));
        assert_eq!(resp.total, 801);
        assert_eq!(resp.items.len(), 1);
        assert_eq!(resp.items[0].workshop_id.0, id);
    }
    assert_eq!(upstream.recorded_searches().len(), 2);
}

#[tokio::test]
async fn steam_search_keeps_steam_hits_with_localized_tag_display_names() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    let mut item = sample_item(9491, "Localized Tag Campaign", 200, None);
    item.tags = vec!["战役".into()];
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("Campaign"),
            Some("Campaigns"),
            6,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item,
            })],
        },
    );

    let app = build_router(state);
    let (_, mode, resp) = search_with_mode(
        &app,
        "/api/v1/items/search?q=Campaign&tag=Campaigns&lang=zh-CN",
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("steam"));
    assert_eq!(resp.total, 1);
    assert_eq!(resp.items[0].workshop_id, WorkshopId(9491));
}

#[tokio::test]
async fn steam_search_respects_enable_read_through_switch_for_exact_lookups() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.sync.enable_read_through = false)
        .unwrap();

    upstream.insert_item(sample_item(6501, "Blocked Read Through URL", 300, None));
    upstream.insert_item(sample_item(
        650100,
        "Blocked Read Through Numeric",
        300,
        None,
    ));
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("TextAllowed"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: sample_item(6502, "TextAllowed Steam Item", 300, None),
            })],
        },
    );

    let app = build_router(state.clone());
    let (_, url_mode, url_resp) = search_with_mode(
        &app,
        "/api/v1/items/search?q=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D6501",
        vec![],
    )
    .await;
    assert_eq!(url_mode.as_deref(), Some("catalog"));
    assert_eq!(url_resp.total, 0);
    assert_eq!(upstream.fetch_count(WorkshopId(6501)), 0);
    assert!(state.repo.get_item(WorkshopId(6501)).unwrap().is_none());

    let (strict_status, _) = json_request(
        &app,
        "GET",
        "/api/v1/items/search?q=%236501&source=steam",
        vec![],
        None,
    )
    .await;
    assert_eq!(strict_status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(upstream.fetch_count(WorkshopId(6501)), 0);

    let (_, _, num_resp) = search_with_mode(&app, "/api/v1/items/search?q=650100", vec![]).await;
    assert_eq!(num_resp.total, 0);
    assert_eq!(upstream.fetch_count(WorkshopId(650100)), 0);

    let (_, text_mode, text_resp) =
        search_with_mode(&app, "/api/v1/items/search?q=TextAllowed", vec![]).await;
    assert_eq!(text_mode.as_deref(), Some("steam"));
    assert_eq!(text_resp.total, 1);
    assert_eq!(text_resp.items[0].workshop_id, WorkshopId(6502));
}

#[tokio::test]
async fn search_omitting_file_type_excludes_indexed_collections_in_steam_and_catalog() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.cache_ttl_secs = 0)
        .unwrap();

    let mut col = sample_item(9701, "Coop Collection Mega", 300, None);
    col.file_type = WorkshopFileType::Collection;
    state.repo.upsert_item(&col, false, true).unwrap();
    state
        .repo
        .upsert_item(&sample_item(9702, "Coop Item Map", 200, None), false, true)
        .unwrap();

    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("Coop"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: sample_item(9703, "Coop Steam Item", 400, None),
            })],
        },
    );

    let app = build_router(state);
    let (_, mode, items_only) = search_with_mode(&app, "/api/v1/items/search?q=Coop", vec![]).await;
    assert_eq!(mode.as_deref(), Some("steam"));
    let steam_ids: Vec<u64> = items_only.items.iter().map(|i| i.workshop_id.0).collect();
    assert_eq!(steam_ids, vec![9703]);

    upstream.set_fail_searches(true);
    let (_, fb_mode, fb) = search_with_mode(&app, "/api/v1/items/search?q=Coop", vec![]).await;
    assert_eq!(fb_mode.as_deref(), Some("catalog-fallback"));
    assert_eq!(
        fb.items.iter().map(|i| i.workshop_id.0).collect::<Vec<_>>(),
        vec![9702]
    );

    let (_, _, col_res) = search_with_mode(
        &app,
        "/api/v1/items/search?q=Coop&fileType=collection&sort=title",
        vec![],
    )
    .await;
    assert_eq!(
        col_res
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9701]
    );
}

#[tokio::test]
async fn search_sets_vary_accept_language_while_preserving_cors() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let app = build_router(state);

    let (status, resp_headers, _) = raw_request(
        &app,
        "GET",
        "/api/v1/items/search?q=VaryTest",
        vec![("Origin", "https://example.test")],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        resp_headers
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok()),
        Some("*")
    );
    let vary_tokens: Vec<String> = resp_headers
        .get_all(header::VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    assert!(
        vary_tokens.iter().any(|t| t == "accept-language"),
        "missing accept-language in Vary: {vary_tokens:?}"
    );
    assert!(
        vary_tokens.iter().any(|t| t == "origin"),
        "CORS vary token lost: {vary_tokens:?}"
    );
}

#[tokio::test]
async fn steam_search_exact_id_prepends_on_page_one_and_uses_native_pages() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    upstream.insert_item(sample_item(610999, "Exact Steam Hit", 400, None));
    for (page, ids) in [(1, vec![9901, 9902]), (2, vec![610999, 9903])] {
        upstream.insert_search_page(
            steam_req(
                QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
                MATCHING_FILE_TYPE_ITEMS,
                page,
                2,
                Some("610999"),
                None,
                0,
            ),
            WorkshopQueryPage {
                total: 2500,
                next_cursor: None,
                outcomes: ids
                    .into_iter()
                    .map(|id| {
                        WorkshopObservation::from(WorkshopFetchOutcome::Found {
                            item: sample_item(id, &format!("Broad Steam {id}"), 200, None),
                        })
                    })
                    .collect(),
            },
        );
    }

    let app = build_router(state);
    let (_, mode1, p1) = search_with_mode(
        &app,
        "/api/v1/items/search?q=610999&page=1&pageSize=2",
        vec![],
    )
    .await;
    assert_eq!(mode1.as_deref(), Some("steam"));
    assert_eq!(p1.total, 2500);
    assert_eq!(
        p1.items.iter().map(|i| i.workshop_id.0).collect::<Vec<_>>(),
        vec![610999, 9901]
    );

    let (_, mode2, p2) = search_with_mode(
        &app,
        "/api/v1/items/search?q=610999&page=2&pageSize=2",
        vec![],
    )
    .await;
    assert_eq!(mode2.as_deref(), Some("steam"));
    assert_eq!(p2.total, 2500);
    assert_eq!(
        p2.items.iter().map(|i| i.workshop_id.0).collect::<Vec<_>>(),
        vec![610999, 9903]
    );
}

#[tokio::test]
async fn search_handles_empty_params_unknown_status_exact_collection_and_trend() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    // 1. Unknown status item
    let mut unknown_item = sample_item(9821, "Unknown Status Item", 100, None);
    unknown_item.status = WorkshopItemStatus::Unknown;
    state.repo.upsert_item(&unknown_item, false, true).unwrap();

    // 2. Local items for catalog fallback ordering check
    let mut prefix_popular = sample_item(6106001, "Popular Prefix Match", 100, None);
    prefix_popular.subscriptions = Some(50_000);
    state
        .repo
        .upsert_item(&prefix_popular, false, true)
        .unwrap();
    let mut exact_low_subs = sample_item(610600, "Exact Low Subs", 200, None);
    exact_low_subs.subscriptions = Some(10);
    state
        .repo
        .upsert_item(&exact_low_subs, false, true)
        .unwrap();

    // 3. Description-only numeric lookup must skip exact GetDetails
    upstream.insert_item(sample_item(610500, "Title Only 610500", 200, None));

    // 4. Bare 6+ digit collection lookup without explicit fileType
    let mut col = sample_item(349900, "Numeric Collection", 300, None);
    col.file_type = WorkshopFileType::Collection;
    upstream.insert_item(col);

    // 5. Empty-query sort=trend uses native Steam results without appending local items
    let mut steam_trend = sample_item(9825, "Trending Map", 400, None);
    steam_trend.subscriptions = Some(1_000);
    upstream.insert_search_page(
        SteamSearchRequest {
            query_type: QUERY_TYPE_RANKED_BY_TREND,
            file_type: MATCHING_FILE_TYPE_ITEMS,
            page: 1,
            num_per_page: 30,
            search_text: None,
            required_tags: Vec::new(),
            language: 0,
            days: Some(7),
            search_text_target: None,
        },
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: steam_trend,
            })],
        },
    );

    let app = build_router(state);

    // Empty documented query params succeed with 200 OK
    let (status, _, _) = search_with_mode(
        &app,
        "/api/v1/items/search?q=&tag=&status=&sort=&page=&pageSize=&lang=&searchTarget=&fileType=&source=",
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Oversized query is rejected with 400 Bad Request
    let long_q = "a".repeat(600);
    let (bad_status, _) = json_request(
        &app,
        "GET",
        &format!("/api/v1/items/search?q={long_q}"),
        vec![],
        None,
    )
    .await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST);

    // status=unknown routes to catalog mode under default_source = steam
    let (_, unk_mode, unk_resp) =
        search_with_mode(&app, "/api/v1/items/search?status=unknown", vec![]).await;
    assert_eq!(unk_mode.as_deref(), Some("catalog"));
    assert_eq!(
        unk_resp
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9821]
    );

    // searchTarget=description skips exact GetDetails lookup
    let (_, _, desc_resp) = search_with_mode(
        &app,
        "/api/v1/items/search?q=610500&searchTarget=description",
        vec![],
    )
    .await;
    assert_eq!(desc_resp.total, 0);
    assert_eq!(upstream.fetch_count(WorkshopId(610500)), 0);

    // Bare 6+ digit collection ID lookup returns the collection
    let (_, _, col_resp) = search_with_mode(&app, "/api/v1/items/search?q=349900", vec![]).await;
    assert_eq!(col_resp.total, 1);
    assert_eq!(col_resp.items[0].workshop_id, WorkshopId(349900));
    assert_eq!(col_resp.items[0].file_type, WorkshopFileType::Collection);

    // Empty-query sort=trend uses native Steam results without appending local DB
    let (_, trend_mode, trend_resp) =
        search_with_mode(&app, "/api/v1/items/search?sort=trend", vec![]).await;
    assert_eq!(trend_mode.as_deref(), Some("steam"));
    assert_eq!(trend_resp.total, 1);
    assert_eq!(
        trend_resp
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9825]
    );

    // Deterministic sort on catalog fallback orders by subscriptions instead of forcing exact first
    upstream.set_fail_searches(true);
    let (_, fb_mode, fb_resp) = search_with_mode(
        &app,
        "/api/v1/items/search?q=610600&sort=subscriptions",
        vec![],
    )
    .await;
    assert_eq!(fb_mode.as_deref(), Some("catalog-fallback"));
    assert_eq!(
        fb_resp
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![6106001, 610600]
    );
}

#[tokio::test]
async fn steam_search_coalesces_concurrent_identical_requests() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.steam_timeout_ms = 2000)
        .unwrap();

    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("Coalesce"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: sample_item(9851, "Coalesce 9851", 200, None),
            })],
        },
    );

    let page1_started = upstream.notify_on_search_page_start(1);
    upstream.set_search_delay(Some(std::time::Duration::from_millis(300)));
    let app = build_router(state);

    let app_a = app.clone();
    let app_b = app.clone();
    let task_a = tokio::spawn(async move {
        search_with_mode(&app_a, "/api/v1/items/search?q=Coalesce", vec![]).await
    });
    let task_b = tokio::spawn(async move {
        page1_started.notified().await;
        search_with_mode(&app_b, "/api/v1/items/search?q=Coalesce", vec![]).await
    });

    let ((_, mode_a, resp_a), (_, mode_b, resp_b)) = tokio::try_join!(task_a, task_b).unwrap();
    assert_eq!(mode_a.as_deref(), Some("steam"));
    assert_eq!(mode_b.as_deref(), Some("steam"));
    assert_eq!(resp_a.items[0].workshop_id, WorkshopId(9851));
    assert_eq!(resp_b.items[0].workshop_id, WorkshopId(9851));
    assert_eq!(upstream.recorded_searches().len(), 1);
}
