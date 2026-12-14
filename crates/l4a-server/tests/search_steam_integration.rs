mod common;

use axum::http::{header, StatusCode};
use chrono::Utc;
use common::{
    admin_json, found_obs, get_status, item, item_with, obs, private_obs, raw_request, sample_item,
    search::{
        assert_q, insert_page, insert_steam_search_results, insert_text_page, search_mode,
        search_result_ids, search_with_mode, steam_req,
    },
    seed_items, steam_app,
};
use l4a_protocol::{SearchResponse, WorkshopFileType, WorkshopId, WorkshopItemStatus};
use l4a_server::{
    db::CatalogIndexPolicy,
    upstream::{
        SteamSearchRequest, SteamSearchTarget, MATCHING_FILE_TYPE_COLLECTIONS,
        MATCHING_FILE_TYPE_ITEMS, QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE, QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
        QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS, QUERY_TYPE_RANKED_BY_TREND,
    },
};

#[tokio::test]
async fn steam_and_catalog_sources_paginate_independently_without_hybrid_merging() {
    let (state, upstream, app) = steam_app();
    seed_items(
        &state.repo,
        &[
            item_with(
                3832010631,
                "L4D2 - Custom Campaigns: Extended Subtitles",
                |i| {
                    i.description = Some("Supported: Prague • Early Days • Hell Ride".into());
                    i.subscriptions = Some(84);
                },
            ),
            item_with(2396847377, "广州增城 （Zengcheng）Lv8.06", |i| {
                i.time_updated = Some(200);
                i.creator_name = Some("长远的梦".into());
                i.subscriptions = Some(1_577_877);
            }),
            item_with(2750097524, "Day Break v2", |i| {
                i.time_updated = Some(300);
                i.subscriptions = Some(36_450);
            }),
        ],
    );

    let early: Vec<_> = [
        (3560883926, "Early Days PART 1/6", 46_600),
        (3561257025, "Early Days PART 6/6", 45_852),
        (3560889923, "Early Days PART 5/6", 45_852),
        (3560888138, "Early Days PART 4/6", 45_874),
        (3560886975, "Early Days PART 3/6", 45_909),
        (3560886114, "Early Days PART 2/6", 45_927),
    ]
    .into_iter()
    .map(|(id, title, subs)| {
        found_obs(item_with(id, title, |i| {
            i.time_updated = Some(500);
            i.file_url = Some(format!("https://cdn.steamusercontent.com/ugc/{id}.vpk"));
            i.subscriptions = Some(subs);
        }))
    })
    .collect();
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
        &early,
    );

    let weak: Vec<_> = [
        (7001, "Weak Map A"),
        (7002, "Weak Map B"),
        (7003, "Weak Map C"),
    ]
    .into_iter()
    .map(|(id, t)| {
        found_obs(item_with(id, t, |i| {
            i.description = Some("Map set near guangzhou".into())
        }))
    })
    .collect();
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
        &weak,
    );

    assert_q(
        &app,
        "q=Early%20Days&page=1&pageSize=4",
        "steam",
        6,
        &[3560883926, 3561257025, 3560889923, 3560888138],
    )
    .await;
    assert_q(
        &app,
        "q=Early%20Days&page=2&pageSize=4",
        "steam",
        6,
        &[3560886975, 3560886114],
    )
    .await;
    assert_q(
        &app,
        "q=guangzhou&page=1&pageSize=2",
        "steam",
        3,
        &[7001, 7002],
    )
    .await;

    let before = upstream.recorded_searches().len();
    assert_q(
        &app,
        "q=guangzhou&source=catalog",
        "catalog",
        1,
        &[2396847377],
    )
    .await;
    assert_eq!(upstream.recorded_searches().len(), before);

    assert_q(
        &app,
        "q=DayBreak&searchSource=CATALOG",
        "catalog",
        1,
        &[2750097524],
    )
    .await;
    assert_q(&app, "q=DayBreak&source=steam", "steam", 0, &[]).await;
}

#[tokio::test]
async fn search_propagates_language_target_filetype_sorts_and_explicit_source_rules() {
    let (state, upstream, app) = steam_app();
    seed_items(
        &state.repo,
        &[
            item_with(9501, "Local Top Map", |i| {
                i.time_updated = Some(1000);
                i.subscriptions = Some(100_000);
                i.time_created = Some(500);
            }),
            item_with(9502, "Alpha Local Map", |i| {
                i.time_updated = Some(3000);
                i.subscriptions = Some(20_000);
                i.time_created = Some(3000);
            }),
            item_with(9503, "Removed Local Map", |i| {
                i.time_updated = Some(500);
                i.status = WorkshopItemStatus::Removed;
                i.time_created = Some(400);
            }),
        ],
    );

    let hi = item_with(9601, "Steam Popular Map", |i| {
        i.time_updated = Some(2000);
        i.subscriptions = Some(50_000);
        i.time_created = Some(2000);
    });
    let lo = item_with(9602, "Steam Newer Map", |i| {
        i.time_updated = Some(4000);
        i.subscriptions = Some(10_000);
        i.time_created = Some(4000);
    });
    for (qt, order) in [
        (
            QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
            vec![hi.clone(), lo.clone()],
        ),
        (
            QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
            vec![lo.clone(), hi.clone()],
        ),
        (QUERY_TYPE_RANKED_BY_PUBLICATION_DATE, vec![lo, hi]),
    ] {
        let req = steam_req(qt, MATCHING_FILE_TYPE_ITEMS, 1, 10, None, None, 0);
        insert_page(
            &upstream,
            req,
            2,
            None,
            order.into_iter().map(found_obs).collect(),
        );
    }

    let _ = search_mode(&app, "q=Early%20Days&lang=zh-CN").await;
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
    let _ = search_mode(
        &app,
        "q=Early%20Days&searchTarget=title&fileType=collection&sort=trend",
    )
    .await;

    let recorded = upstream.recorded_searches();
    assert_eq!(
        (
            recorded[0].language,
            recorded[1].language,
            recorded[2].language
        ),
        (6, 0, 7)
    );
    assert_eq!(recorded[3].query_type, QUERY_TYPE_RANKED_BY_TREND);
    assert_eq!(recorded[3].days, Some(7));
    assert_eq!(recorded[3].file_type, MATCHING_FILE_TYPE_COLLECTIONS);
    assert_eq!(
        recorded[3].search_text_target,
        Some(SteamSearchTarget::Title)
    );

    assert_q(
        &app,
        "sort=subscriptions&pageSize=10",
        "steam",
        2,
        &[9601, 9602],
    )
    .await;
    assert_q(&app, "sort=updated&pageSize=10", "steam", 2, &[9602, 9601]).await;
    assert_q(&app, "sort=newest&pageSize=10", "steam", 2, &[9602, 9601]).await;

    let count_before = upstream.recorded_searches().len();
    assert_q(
        &app,
        "source=catalog&sort=subscriptions&pageSize=10",
        "catalog",
        3,
        &[9501, 9502, 9503],
    )
    .await;

    for params in ["sort=title", "sort=updated_asc", "status=removed"] {
        let (status, mode, _) = search_mode(&app, params).await;
        assert_eq!(
            (status, mode.as_deref()),
            (StatusCode::OK, Some("catalog")),
            "{params}"
        );
    }
    for bad in [
        "source=steam&sort=title",
        "source=steam&sort=updated_asc",
        "source=steam&status=removed",
        "source=catalog&sort=trend",
        "source=catalog&sort=toprated",
        "source=hybrid",
    ] {
        assert_eq!(
            get_status(&app, &format!("/api/v1/items/search?{bad}")).await,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }

    let admin_res: SearchResponse =
        admin_json(&app, "GET", "/api/v1/admin/items/search?q=Local", None).await;
    assert_eq!(admin_res.total, 3);
    assert_eq!(upstream.recorded_searches().len(), count_before);
}

#[tokio::test]
async fn search_direct_url_long_id_fallback_strict_steam_timeout_and_cache_dedup() {
    let (state, upstream, app) = steam_app();
    state
        .config_store
        .update(|cfg| cfg.search.steam_timeout_ms = 500)
        .unwrap();

    state
        .repo
        .upsert_item(&item(6200, "Local Survival Map"), false, true)
        .unwrap();
    upstream.insert_item(sample_item(
        6101,
        "Direct URL Map",
        200,
        Some("https://cdn.steamusercontent.com/ugc/6101.vpk"),
    ));
    upstream.insert_outcome(
        WorkshopId(6102),
        obs(item(6102, "Wrong App Map"), true, Some(4000)),
    );
    state
        .repo
        .apply_upstream_outcomes(&[private_obs(6103, Utc::now())])
        .unwrap();
    upstream.insert_item(sample_item(610400, "Long Numeric Match", 300, None));
    insert_text_page(
        &upstream,
        "Survival",
        0,
        vec![found_obs(sample_item(
            6201,
            "Steam Survival Match",
            400,
            None,
        ))],
    );

    let url_q = |id| {
        format!("q=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D{id}")
    };
    assert_q(&app, &url_q(6101), "steam", 1, &[6101]).await;
    assert_q(&app, &url_q(6102), "steam", 0, &[]).await;
    assert_q(&app, &url_q(6103), "steam", 0, &[]).await;
    assert_eq!(upstream.fetch_count(WorkshopId(6103)), 0);

    assert_q(&app, "q=610400", "steam", 1, &[610400]).await;

    let before = upstream.recorded_searches().len();
    assert_q(&app, "q=Survival", "steam", 1, &[6201]).await;
    assert_q(&app, "q=Survival", "steam", 1, &[6201]).await;
    assert_eq!(upstream.recorded_searches().len() - before, 1);

    upstream.set_fail_searches(true);
    assert_q(&app, "q=Local", "catalog-fallback", 1, &[6200]).await;
    assert_eq!(
        get_status(&app, "/api/v1/items/search?q=Local&source=steam").await,
        StatusCode::SERVICE_UNAVAILABLE
    );

    upstream.set_fail_searches(false);
    upstream.set_search_delay(Some(std::time::Duration::from_millis(800)));
    assert_q(&app, "q=Local", "catalog-fallback", 1, &[6200]).await;
    assert_eq!(
        get_status(&app, "/api/v1/items/search?q=Local&source=steam").await,
        StatusCode::SERVICE_UNAVAILABLE
    );

    upstream.set_search_delay(None);
    state
        .config_store
        .update(|cfg| cfg.search.default_source = l4a_protocol::SearchSource::Catalog)
        .unwrap();
    let count_before_cat = upstream.recorded_searches().len();
    assert_q(&app, "q=Survival", "catalog", 1, &[6200]).await;
    assert_eq!(upstream.recorded_searches().len(), count_before_cat);
    assert_q(&app, "q=Survival&source=steam", "steam", 1, &[6201]).await;
}

#[tokio::test]
async fn exact_search_checks_the_consumer_app_of_public_detail_cache_rows() {
    let (state, upstream, app) = steam_app();
    for (id, app_id) in [(610201, 4000), (610202, 550), (610203, 4000)] {
        let rec = item(id, "A public result");
        if id == 610203 {
            state
                .repo
                .apply_upstream_outcomes_with_policy(
                    &[found_obs(rec.clone())],
                    CatalogIndexPolicy::CacheOnly,
                )
                .unwrap();
        }
        upstream.insert_outcome(WorkshopId(id), obs(rec, true, Some(app_id)));
    }
    for id in [610201, 610202] {
        assert_eq!(
            get_status(&app, &format!("/api/v1/items/{id}")).await,
            StatusCode::OK
        );
        assert_eq!(upstream.fetch_count(WorkshopId(id)), 1);
    }
    for (id, expected) in [(610201, vec![]), (610202, vec![610202]), (610203, vec![])] {
        let q = format!("q=steam%3A%2F%2Furl%2FCommunityFilePage%2F{id}");
        assert_eq!(
            search_result_ids(&app, &q).await,
            (expected.len() as u64, expected)
        );
        assert_eq!(upstream.fetch_count(WorkshopId(id)), 1);
    }
}

#[tokio::test]
async fn steam_search_uses_single_page_native_paging() {
    let (state, upstream, app) = steam_app();
    state
        .repo
        .upsert_item(
            &item_with(9199, "Broad Local Map", |i| i.subscriptions = Some(90_000)),
            false,
            true,
        )
        .unwrap();
    for (page, id) in [(1, 9201), (13, 9213)] {
        let req = steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            page,
            1,
            Some("Broad"),
            None,
            0,
        );
        insert_page(
            &upstream,
            req,
            801,
            None,
            vec![found_obs(item(id, &format!("Steam Map {id}")))],
        );
        assert_q(
            &app,
            &format!("q=Broad&page={page}&pageSize=1"),
            "steam",
            801,
            &[id],
        )
        .await;
    }
    assert_eq!(upstream.recorded_searches().len(), 2);
}

#[tokio::test]
async fn steam_search_keeps_steam_hits_with_localized_tag_display_names() {
    let (_state, upstream, app) = steam_app();
    let rec = item_with(9491, "Localized Tag Campaign", |i| {
        i.tags = vec!["战役".into()]
    });
    let req = steam_req(
        QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
        MATCHING_FILE_TYPE_ITEMS,
        1,
        30,
        Some("Campaign"),
        Some("Campaigns"),
        6,
    );
    insert_page(&upstream, req, 1, None, vec![found_obs(rec)]);
    assert_q(
        &app,
        "q=Campaign&tag=Campaigns&lang=zh-CN",
        "steam",
        1,
        &[9491],
    )
    .await;
}

#[tokio::test]
async fn steam_search_respects_enable_read_through_switch_for_exact_lookups() {
    let (state, upstream, app) = steam_app();
    state
        .config_store
        .update(|cfg| cfg.sync.enable_read_through = false)
        .unwrap();

    upstream.insert_item(item(6501, "Blocked Read Through URL"));
    upstream.insert_item(item(650100, "Blocked Read Through Numeric"));
    insert_text_page(
        &upstream,
        "TextAllowed",
        0,
        vec![found_obs(item(6502, "TextAllowed Steam Item"))],
    );

    assert_q(
        &app,
        "q=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D6501",
        "catalog",
        0,
        &[],
    )
    .await;
    assert_eq!(upstream.fetch_count(WorkshopId(6501)), 0);
    assert!(state.repo.get_item(WorkshopId(6501)).unwrap().is_none());

    assert_eq!(
        get_status(&app, "/api/v1/items/search?q=%236501&source=steam").await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(upstream.fetch_count(WorkshopId(6501)), 0);

    assert_q(&app, "q=650100", "steam", 0, &[]).await;
    assert_eq!(upstream.fetch_count(WorkshopId(650100)), 0);

    assert_q(&app, "q=TextAllowed", "steam", 1, &[6502]).await;
}

#[tokio::test]
async fn search_omitting_file_type_excludes_indexed_collections_in_steam_and_catalog() {
    let (state, upstream, app) = steam_app();
    state
        .config_store
        .update(|cfg| cfg.search.cache_ttl_secs = 0)
        .unwrap();

    let col = item_with(9701, "Coop Collection Mega", |i| {
        i.file_type = WorkshopFileType::Collection
    });
    seed_items(&state.repo, &[col, item(9702, "Coop Item Map")]);
    insert_text_page(
        &upstream,
        "Coop",
        0,
        vec![found_obs(item(9703, "Coop Steam Item"))],
    );

    assert_q(&app, "q=Coop", "steam", 1, &[9703]).await;
    upstream.set_fail_searches(true);
    assert_q(&app, "q=Coop", "catalog-fallback", 1, &[9702]).await;
    assert_q(
        &app,
        "q=Coop&fileType=collection&sort=title",
        "catalog",
        1,
        &[9701],
    )
    .await;
}

#[tokio::test]
async fn search_sets_vary_accept_language_while_preserving_cors() {
    let (_state, _upstream, app) = steam_app();
    let (status, hdrs, _) = raw_request(
        &app,
        "GET",
        "/api/v1/items/search?q=VaryTest",
        vec![("Origin", "https://example.test")],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        hdrs.get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok()),
        Some("*")
    );
    let vary_tokens: Vec<_> = hdrs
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
    let (_state, upstream, app) = steam_app();
    upstream.insert_item(sample_item(610999, "Exact Steam Hit", 400, None));
    for (page, ids) in [(1, vec![9901, 9902]), (2, vec![610999, 9903])] {
        let req = steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            page,
            2,
            Some("610999"),
            None,
            0,
        );
        let outcomes = ids
            .into_iter()
            .map(|id| found_obs(item(id, &format!("Broad Steam {id}"))))
            .collect();
        insert_page(&upstream, req, 2500, None, outcomes);
    }
    assert_q(
        &app,
        "q=610999&page=1&pageSize=2",
        "steam",
        2500,
        &[610999, 9901],
    )
    .await;
    assert_q(
        &app,
        "q=610999&page=2&pageSize=2",
        "steam",
        2500,
        &[610999, 9903],
    )
    .await;
}

#[tokio::test]
async fn search_handles_empty_params_unknown_status_exact_collection_and_trend() {
    let (state, upstream, app) = steam_app();
    seed_items(
        &state.repo,
        &[
            item_with(9821, "Unknown Status Item", |i| {
                i.status = WorkshopItemStatus::Unknown
            }),
            item_with(6106001, "Popular Prefix Match", |i| {
                i.subscriptions = Some(50_000)
            }),
            item_with(610600, "Exact Low Subs", |i| i.subscriptions = Some(10)),
        ],
    );
    upstream.insert_item(item(610500, "Title Only 610500"));
    upstream.insert_item(item_with(349900, "Numeric Collection", |i| {
        i.file_type = WorkshopFileType::Collection
    }));
    let trend = item_with(9825, "Trending Map", |i| i.subscriptions = Some(1_000));
    insert_page(
        &upstream,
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
        1,
        None,
        vec![found_obs(trend)],
    );

    assert_eq!(
        search_mode(
            &app,
            "q=&tag=&status=&sort=&page=&pageSize=&lang=&searchTarget=&fileType=&source="
        )
        .await
        .0,
        StatusCode::OK
    );
    let long_q = "a".repeat(600);
    assert_eq!(
        get_status(&app, &format!("/api/v1/items/search?q={long_q}")).await,
        StatusCode::BAD_REQUEST
    );

    assert_q(&app, "status=unknown", "catalog", 1, &[9821]).await;
    assert_q(&app, "q=610500&searchTarget=description", "steam", 0, &[]).await;
    assert_eq!(upstream.fetch_count(WorkshopId(610500)), 0);

    let col_resp = assert_q(&app, "q=349900", "steam", 1, &[349900]).await;
    assert_eq!(col_resp.items[0].file_type, WorkshopFileType::Collection);
    assert_q(&app, "sort=trend", "steam", 1, &[9825]).await;

    upstream.set_fail_searches(true);
    assert_q(
        &app,
        "q=610600&sort=subscriptions",
        "catalog-fallback",
        2,
        &[6106001, 610600],
    )
    .await;
}

#[tokio::test]
async fn steam_search_coalesces_concurrent_identical_requests() {
    let (state, upstream, app) = steam_app();
    state
        .config_store
        .update(|cfg| cfg.search.steam_timeout_ms = 2000)
        .unwrap();
    insert_text_page(
        &upstream,
        "Coalesce",
        0,
        vec![found_obs(item(9851, "Coalesce 9851"))],
    );

    let page1_started = upstream.notify_on_search_page_start(1);
    upstream.set_search_delay(Some(std::time::Duration::from_millis(300)));

    let (app_a, app_b) = (app.clone(), app.clone());
    let task_a = tokio::spawn(async move { search_mode(&app_a, "q=Coalesce").await });
    let task_b = tokio::spawn(async move {
        page1_started.notified().await;
        search_mode(&app_b, "q=Coalesce").await
    });

    let ((_, mode_a, resp_a), (_, mode_b, resp_b)) = tokio::try_join!(task_a, task_b).unwrap();
    assert_eq!(
        (mode_a.as_deref(), mode_b.as_deref()),
        (Some("steam"), Some("steam"))
    );
    assert_eq!(
        (resp_a.items[0].workshop_id, resp_b.items[0].workshop_id),
        (WorkshopId(9851), WorkshopId(9851))
    );
    assert_eq!(upstream.recorded_searches().len(), 1);
}
