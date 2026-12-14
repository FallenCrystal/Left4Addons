mod workshop_support;

use axum::{
    extract::Query,
    http::{HeaderMap, HeaderValue, StatusCode},
    routing::{get, post},
    Form, Json, Router,
};
use l4a_core::steam::MockSteamBridge;
use l4a_core::workshop::{
    CatalogBackendProvider, SteamBridgeProvider, SteamWebApiProvider, WorkshopError,
    WorkshopProvider,
};
use l4a_protocol::{SearchQuery, SearchSource, WorkshopFetchOutcome, WorkshopFileType, WorkshopId};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use workshop_support::{
    catalog_item_json, catalog_provider, catalog_search_json, resolver, sdk_item, search_q,
    start_router, steam_collections_json, steam_details_json, steam_web_provider, test_mirror,
};

fn sdk_provider(sdk: Arc<MockSteamBridge>) -> Arc<dyn WorkshopProvider> {
    Arc::new(SteamBridgeProvider::new(sdk))
}

#[tokio::test]
async fn steam_web_api_maps_active_removed_and_private_statuses() {
    let base_url = start_router(Router::new().route(
        "/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
        post(|Form(_params): Form<HashMap<String, String>>| async {
            Json(steam_details_json(vec![
                json!({
                    "publishedfileid": "101",
                    "result": 1,
                    "title": "Active Map",
                    "file_url": "https://cdn.example/101.vpk",
                    "file_size": "2048",
                    "time_updated": 1_700_000_100,
                    "tags": [{"tag": "Campaign"}]
                }),
                json!({ "publishedfileid": "102", "result": 9 }),
                json!({ "publishedfileid": "103", "result": 15 }),
                json!({ "publishedfileid": "104", "result": 16 }),
                json!({ "publishedfileid": "105", "result": 2 }),
                json!({ "publishedfileid": "106" }),
            ]))
        }),
    ))
    .await;

    let provider = SteamWebApiProvider::with_base_url(base_url, test_mirror());
    let ids = [101, 102, 103, 104, 105, 106].map(WorkshopId);
    let outcomes = provider.fetch_items(&ids).await.unwrap();
    assert_eq!(outcomes.len(), 3);

    match &outcomes[0] {
        WorkshopFetchOutcome::Found { item } => {
            assert_eq!(item.title, "Active Map");
            assert_eq!(
                item.file_url.as_deref(),
                Some("https://cdn.example/101.vpk")
            );
            assert_eq!(item.file_size, Some(2048));
            assert_eq!(item.tags, vec!["Campaign"]);
        }
        other => panic!("unexpected outcome[0]: {other:?}"),
    }
    assert!(matches!(outcomes[1], WorkshopFetchOutcome::Removed { .. }));
    assert!(matches!(
        outcomes[2],
        WorkshopFetchOutcome::PrivateOrUnavailable { .. }
    ));
}

#[tokio::test]
async fn resolver_merges_sdk_dependencies_with_web_api_file_url() {
    let sdk = Arc::new(MockSteamBridge::new(true));
    let id_1 = WorkshopId(501);
    let dep_id = WorkshopId(502);
    sdk.insert_item(sdk_item(501, "Campaign Part 1", &[502]));

    let base_url = start_router(Router::new().route(
        "/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
        post(|| async {
            Json(steam_details_json(vec![
                json!({
                    "publishedfileid": "501",
                    "result": 1,
                    "title": "Campaign Part 1",
                    "file_url": "https://cdn.example/501.vpk"
                }),
                json!({ "publishedfileid": "503", "result": 9 }),
            ]))
        }),
    ))
    .await;

    let res = resolver(vec![sdk_provider(sdk), steam_web_provider(base_url)]);
    let (outcomes, warnings) = res.fetch_items(&[id_1, WorkshopId(503)]).await.unwrap();
    assert!(warnings.is_empty());
    assert_eq!(outcomes.len(), 2);

    match &outcomes[0] {
        WorkshopFetchOutcome::Found { item } => {
            assert_eq!(
                item.file_url.as_deref(),
                Some("https://cdn.example/501.vpk")
            );
            assert_eq!(item.dependencies.len(), 1);
            assert_eq!(item.dependencies[0].workshop_id, dep_id);
        }
        other => panic!("expected merged item, got {other:?}"),
    }
    assert!(matches!(outcomes[1], WorkshopFetchOutcome::Removed { .. }));
}

#[tokio::test]
async fn catalog_backend_accepts_legacy_sources_without_falling_back_to_sdk() {
    let catalog_url = start_router(Router::new().route(
        "/api/v1/items/batch",
        post(|| async {
            Json(json!({
                "items": [
                    catalog_item_json("901", "Standalone Skin", Some("https://cdn.steamusercontent.com/ugc/901/skin.vpk"), "user_contribution"),
                    catalog_item_json("902", "Current Catalog Item", Some("https://cdn.steamusercontent.com/ugc/902/item.vpk"), "catalog_server"),
                ],
                "missingIds": []
            }))
        }),
    ))
    .await;

    // Unavailable SDK bridge: if resolver wrongly falls through for empty dependencies, it would emit a warning.
    let res = resolver(vec![
        catalog_provider(catalog_url),
        sdk_provider(Arc::new(MockSteamBridge::new(false))),
    ]);

    let ids = [WorkshopId(901), WorkshopId(902)];
    let (outcomes, warnings) = res.fetch_items(&ids).await.unwrap();
    assert!(
        warnings.is_empty(),
        "Catalog hit with file_url and authoritative empty dependencies should not invoke SDK: {warnings:?}"
    );
    assert_eq!(
        outcomes
            .iter()
            .map(WorkshopFetchOutcome::workshop_id)
            .collect::<Vec<_>>(),
        ids
    );
}

#[tokio::test]
async fn resolver_search_preserves_provider_errors_and_uses_default_pagination() {
    let seen_query = Arc::new(Mutex::new(HashMap::<String, String>::new()));
    let seen_clone = Arc::clone(&seen_query);
    let ok_url = start_router(Router::new().route(
        "/api/v1/items/search",
        get(move |Query(params): Query<HashMap<String, String>>| {
            let seen = Arc::clone(&seen_clone);
            async move {
                *seen.lock().unwrap() = params;
                Json(catalog_search_json(vec![], 30))
            }
        }),
    ))
    .await;

    let (resp, warnings) = resolver(vec![catalog_provider(ok_url)])
        .search(&SearchQuery::default())
        .await
        .unwrap();
    assert!(warnings.is_empty());
    assert_eq!((resp.page, resp.page_size), (1, 30));
    {
        let recorded = seen_query.lock().unwrap();
        assert_eq!(recorded.get("page").map(String::as_str), Some("1"));
        assert_eq!(recorded.get("pageSize").map(String::as_str), Some("30"));
    }

    let failing_url = start_router(Router::new().route(
        "/api/v1/items/search",
        get(|| async { (StatusCode::BAD_GATEWAY, "upstream unavailable") }),
    ))
    .await;
    let err = resolver(vec![catalog_provider(failing_url)])
        .search(&SearchQuery::default())
        .await
        .expect_err("502 response should fail search");
    assert!(
        matches!(err, WorkshopError::HttpStatus { status: 502, .. }),
        "expected HttpStatus 502 instead of Unsupported, got {err:?}"
    );

    let err = resolver(vec![])
        .search(&SearchQuery::default())
        .await
        .expect_err("resolver with no search providers should be Unsupported");
    assert!(matches!(err, WorkshopError::Unsupported(_)));
}

#[tokio::test(start_paused = true)]
async fn catalog_backend_search_deadline_accommodates_steam_timeout_and_sqlite_fallback() {
    use l4a_core::workshop::providers::catalog_backend::SEARCH_TIMEOUT;

    let combined_server_budget = Duration::from_secs(15 + 2 + 5);
    assert!(
        SEARCH_TIMEOUT >= combined_server_budget + Duration::from_secs(5),
        "SEARCH_TIMEOUT ({SEARCH_TIMEOUT:?}) must exceed combined server budget plus transfer margin"
    );

    let url = start_router(Router::new().route(
        "/api/v1/items/search",
        get(|| async {
            tokio::time::sleep(Duration::from_millis(21_500)).await;
            let mut headers = HeaderMap::new();
            headers.insert(
                "x-l4a-search-mode",
                HeaderValue::from_static("catalog-fallback"),
            );
            (
                headers,
                Json(catalog_search_json(
                    vec![catalog_item_json(
                        "777001",
                        "Recovered SQLite Fallback Item",
                        None,
                        "catalog_server",
                    )],
                    30,
                )),
            )
        }),
    ))
    .await;

    let provider = CatalogBackendProvider::new(url, test_mirror());
    assert_eq!(provider.search_timeout(), SEARCH_TIMEOUT);

    let resp = provider
        .search(&search_q(Some("Recovered"), None))
        .await
        .expect("21.5s server fallback must complete within desktop SEARCH_TIMEOUT");
    assert_eq!(resp.total, 1);
    assert_eq!(resp.items[0].workshop_id, WorkshopId(777001));
}

#[tokio::test]
async fn resolver_search_resolves_workshop_ids_and_links_via_sdk_and_web_api_without_catalog() {
    let sdk = Arc::new(MockSteamBridge::new(true));
    let item_id = WorkshopId(2_814_104_912);
    sdk.insert_item(sdk_item(
        2_814_104_912,
        "Chernobyl: Chapter One",
        &[2_814_105_100],
    ));

    let base_url = start_router(
        Router::new()
            .route(
                "/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
                post(|Form(params): Form<HashMap<String, String>>| async move {
                    let id = params
                        .get("publishedfileids[0]")
                        .cloned()
                        .unwrap_or_default();
                    let detail = match id.as_str() {
                        "2814104912" => json!({
                            "publishedfileid": "2814104912",
                            "result": 1,
                            "filetype": 0,
                            "title": "Chernobyl: Chapter One",
                            "file_url": "https://cdn.example/chernobyl.vpk",
                            "file_size": 8192,
                            "tags": [{"tag": "Campaigns"}]
                        }),
                        "3499001245" => json!({
                            "publishedfileid": "3499001245",
                            "result": 1,
                            "filetype": 2,
                            "title": "Friday Coop Pack",
                            "tags": [{"tag": "Campaigns"}]
                        }),
                        _ => json!({ "publishedfileid": id, "result": 9 }),
                    };
                    Json(steam_details_json(vec![detail]))
                }),
            )
            .route(
                "/ISteamRemoteStorage/GetCollectionDetails/v1/",
                post(|Form(params): Form<HashMap<String, String>>| async move {
                    let id = params
                        .get("publishedfileids[0]")
                        .cloned()
                        .unwrap_or_default();
                    let detail = if id == "3499001245" {
                        json!({
                            "publishedfileid": "3499001245",
                            "result": 1,
                            "children": [{"publishedfileid": "2814104912"}]
                        })
                    } else {
                        json!({ "publishedfileid": id, "result": 9 })
                    };
                    Json(steam_collections_json(vec![detail]))
                }),
            ),
    )
    .await;

    let res = resolver(vec![
        sdk_provider(sdk),
        steam_web_provider(base_url.clone()),
    ]);

    for q in [None, Some("chernobyl")] {
        assert!(matches!(
            res.search(&search_q(q, None)).await,
            Err(WorkshopError::Unsupported(_))
        ));
    }

    for raw_q in [
        "2814104912",
        "#2814104912",
        "0002814104912",
        "https://steamcommunity.com/sharedfiles/filedetails/?id=2814104912&searchtext=coop",
        "steamcommunity.com/workshop/filedetails/?id=2814104912",
        "steam://url/CommunityFilePage/2814104912/",
    ] {
        let (resp, _) = res
            .search(&search_q(Some(raw_q), None))
            .await
            .unwrap_or_else(|e| panic!("direct query {raw_q} failed: {e}"));
        assert_eq!(resp.total, 1, "query={raw_q}");
        assert_eq!(resp.items[0].workshop_id, item_id);
        assert_eq!(resp.items[0].dependencies.len(), 1);
        assert_eq!(
            resp.items[0].file_url.as_deref(),
            Some("https://cdn.example/chernobyl.vpk")
        );
    }

    let (col_resp, _) = res
        .search(&search_q(
            Some("https://steamcommunity.com/sharedfiles/filedetails/?id=3499001245"),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(col_resp.total, 1);
    assert_eq!(col_resp.items[0].file_type, WorkshopFileType::Collection);
    assert_eq!(col_resp.items[0].collection_children, vec![item_id]);

    let broken_catalog_url = start_router(Router::new().route(
        "/api/v1/items/search",
        get(|| async { (StatusCode::BAD_GATEWAY, "catalog offline") }),
    ))
    .await;
    let fallback_res = resolver(vec![
        catalog_provider(broken_catalog_url),
        steam_web_provider(base_url),
    ]);
    let (fallback_resp, fallback_warnings) = fallback_res
        .search(&search_q(Some("2814104912"), None))
        .await
        .unwrap();
    assert_eq!(fallback_resp.total, 1);
    assert_eq!(fallback_resp.items[0].workshop_id, item_id);
    assert!(!fallback_warnings.is_empty());
}

#[tokio::test]
async fn resolver_supplements_catalog_200_empty_direct_queries_and_distinguishes_tombstone_from_error(
) {
    let sdk = Arc::new(MockSteamBridge::new(true));
    let private_id = WorkshopId(777_000_111);
    sdk.insert_item(sdk_item(777_000_111, "Friends-Only Coop Campaign", &[]));

    let seen_catalog_queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_catalog_clone = Arc::clone(&seen_catalog_queries);
    let catalog_url = start_router(
        Router::new()
            .route(
                "/api/v1/items/search",
                get(move |Query(params): Query<HashMap<String, String>>| {
                    let seen = Arc::clone(&seen_catalog_clone);
                    async move {
                        if let Some(q) = params.get("q") {
                            seen.lock().unwrap().push(q.clone());
                        }
                        Json(catalog_search_json(vec![], 24))
                    }
                }),
            )
            .route(
                "/api/v1/items/batch",
                post(|| async {
                    panic!("Catalog /api/v1/items/batch must not be re-queried during search supplement");
                    #[allow(unreachable_code)]
                    Json(json!({ "items": [] }))
                }),
            ),
    )
    .await;

    let web_url = start_router(Router::new().route(
        "/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
        post(|Form(params): Form<HashMap<String, String>>| async move {
            let id = params
                .get("publishedfileids[0]")
                .cloned()
                .unwrap_or_default();
            let detail = if id == "400099999" {
                json!({
                    "publishedfileid": "400099999",
                    "consumer_app_id": 4000,
                    "result": 1,
                    "title": "Garry's Mod Addon"
                })
            } else {
                json!({ "publishedfileid": id, "result": 9 })
            };
            Json(steam_details_json(vec![detail]))
        }),
    ))
    .await;

    let res = resolver(vec![
        catalog_provider(catalog_url),
        sdk_provider(sdk),
        steam_web_provider(web_url),
    ]);

    let (resp, _) = res
        .search(&search_q(
            Some("steamcommunity.com/sharedfiles/filedetails/?id=777000111"),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(resp.total, 1);
    assert_eq!(resp.items[0].workshop_id, private_id);
    assert_eq!(resp.items[0].title, "Friends-Only Coop Campaign");
    assert_eq!(
        seen_catalog_queries.lock().unwrap().as_slice(),
        &["https://steamcommunity.com/sharedfiles/filedetails/?id=777000111".to_string()]
    );

    // Non-L4D2 item (consumer_app_id != 550) and tombstoned (result=9) return empty items.
    for id in ["400099999", "999888777"] {
        let (empty_resp, _) = res.search(&search_q(Some(id), None)).await.unwrap();
        assert!(empty_resp.items.is_empty());
        assert_eq!(empty_resp.total, 0);
    }

    let dead_web_url = start_router(
        Router::new()
            .route(
                "/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
                post(|| async { (StatusCode::BAD_GATEWAY, "steam down") }),
            )
            .route(
                "/ISteamRemoteStorage/GetCollectionDetails/v1/",
                post(|| async {
                    panic!("GetCollectionDetails must not be called when all item providers already failed");
                    #[allow(unreachable_code)]
                    (StatusCode::BAD_GATEWAY, "steam down")
                }),
            ),
    )
    .await;
    assert!(matches!(
        resolver(vec![steam_web_provider(dead_web_url)])
            .search(&search_q(Some("2814104912"), None))
            .await,
        Err(WorkshopError::Provider(_))
    ));
}

#[tokio::test]
async fn catalog_backend_provider_forwards_explicit_search_source_and_omits_default() {
    let seen_sources = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
    let seen_clone = Arc::clone(&seen_sources);
    let url = start_router(Router::new().route(
        "/api/v1/items/search",
        get(move |Query(params): Query<HashMap<String, String>>| {
            let seen = Arc::clone(&seen_clone);
            async move {
                seen.lock().unwrap().push(params.get("source").cloned());
                Json(catalog_search_json(vec![], 24))
            }
        }),
    ))
    .await;

    let provider = CatalogBackendProvider::new(url, test_mirror());
    for source in [None, Some(SearchSource::Steam), Some(SearchSource::Catalog)] {
        provider
            .search(&search_q(Some("yama"), source))
            .await
            .unwrap();
    }

    assert_eq!(
        seen_sources.lock().unwrap().as_slice(),
        &[None, Some("steam".to_owned()), Some("catalog".to_owned())]
    );
}

#[tokio::test]
async fn resolver_search_respects_explicit_search_source_and_extracts_json_errors() {
    let sdk = Arc::new(MockSteamBridge::new(true));
    let steam_only_id = WorkshopId(888_000_111);
    sdk.insert_item(sdk_item(888_000_111, "Steam Only Direct Item", &[]));

    let empty_catalog_url = start_router(Router::new().route(
        "/api/v1/items/search",
        get(|| async { Json(catalog_search_json(vec![], 24)) }),
    ))
    .await;
    let empty_resolver = resolver(vec![
        catalog_provider(empty_catalog_url),
        sdk_provider(sdk.clone()),
    ]);
    let (cat_resp, _) = empty_resolver
        .search(&search_q(Some("#888000111"), Some(SearchSource::Catalog)))
        .await
        .unwrap();
    assert!(
        cat_resp.items.is_empty(),
        "explicit SearchSource::Catalog must not supplement from Steam providers"
    );

    let err_catalog_url = start_router(Router::new().route(
        "/api/v1/items/search",
        get(|Query(params): Query<HashMap<String, String>>| async move {
            let (status, msg) = match params.get("source").map(String::as_str) {
                Some("steam") => (StatusCode::SERVICE_UNAVAILABLE, "Steam 搜索暂不可用"),
                Some("catalog") => (StatusCode::BAD_GATEWAY, "Catalog 暂不可用"),
                _ => (StatusCode::BAD_REQUEST, "不支持该排序"),
            };
            (status, Json(json!({ "error": msg })))
        }),
    ))
    .await;
    let err_resolver = resolver(vec![
        catalog_provider(err_catalog_url),
        sdk_provider(sdk.clone()),
    ]);

    for (source, expected_status, expected_msg) in [
        (Some(SearchSource::Steam), 503, "Steam 搜索暂不可用"),
        (Some(SearchSource::Catalog), 502, "Catalog 暂不可用"),
        (None, 400, "不支持该排序"),
    ] {
        let err = err_resolver
            .search(&search_q(Some("#888000111"), source))
            .await
            .expect_err("HTTP error must surface instead of falling back");
        assert!(
            matches!(err, WorkshopError::HttpStatus { status, ref body } if status == expected_status && body == expected_msg),
            "unexpected error for {source:?}: {err:?}"
        );
    }

    let sdk_only = resolver(vec![sdk_provider(sdk)]);
    assert!(matches!(
        sdk_only
            .search(&search_q(Some("#888000111"), Some(SearchSource::Catalog)))
            .await,
        Err(WorkshopError::Unsupported(_))
    ));
    let (sdk_steam_resp, _) = sdk_only
        .search(&search_q(Some("#888000111"), Some(SearchSource::Steam)))
        .await
        .unwrap();
    assert_eq!(sdk_steam_resp.total, 1);
    assert_eq!(sdk_steam_resp.items[0].workshop_id, steam_only_id);
}
