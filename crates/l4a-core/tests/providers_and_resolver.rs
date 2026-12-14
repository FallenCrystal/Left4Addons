mod workshop_support;

use axum::{
    extract::Query,
    http::{HeaderMap, HeaderValue, StatusCode},
    routing::{get, post},
    Form, Json, Router,
};
use chrono::Utc;
use l4a_core::mirror::MirrorRouter;
use l4a_core::steam::MockSteamBridge;
use l4a_core::workshop::{
    CatalogBackendProvider, SourceRoutingPolicy, SteamBridgeProvider, SteamWebApiProvider,
    WorkshopError, WorkshopProvider, WorkshopResolver,
};
use l4a_protocol::{
    MetadataSource, SearchQuery, SearchSource, WorkshopDependency, WorkshopFetchOutcome,
    WorkshopFileType, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use workshop_support::start_router;

#[tokio::test]
async fn steam_web_api_maps_active_removed_and_private_statuses() {
    let app = Router::new().route(
        "/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
        post(|Form(_params): Form<HashMap<String, String>>| async {
            Json(json!({
                "response": {
                    "publishedfiledetails": [
                        {
                            "publishedfileid": "101",
                            "result": 1,
                            "title": "Active Map",
                            "file_url": "https://cdn.example/101.vpk",
                            "file_size": "2048",
                            "time_updated": 1700000100,
                            "tags": [{"tag": "Campaign"}]
                        },
                        {
                            "publishedfileid": "102",
                            "result": 9
                        },
                        {
                            "publishedfileid": "103",
                            "result": 15
                        },
                        {
                            "publishedfileid": "104",
                            "result": 16
                        },
                        {
                            "publishedfileid": "105",
                            "result": 2
                        },
                        {
                            "publishedfileid": "106"
                        }
                    ]
                }
            }))
        }),
    );

    let base_url = start_router(app).await;
    let provider = SteamWebApiProvider::with_base_url(base_url, Arc::new(MirrorRouter::empty()));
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
    let id_1 = WorkshopId::new(501).unwrap();
    let dep_id = WorkshopId::new(502).unwrap();
    sdk.insert_item(WorkshopItemRecord {
        workshop_id: id_1,
        file_type: WorkshopFileType::Item,
        status: WorkshopItemStatus::Active,
        title: "Campaign Part 1".into(),
        description: None,
        creator_steam_id: Some("76561198000000010".into()),
        creator_name: Some("Author".into()),
        preview_url: None,
        previews: Vec::new(),
        file_url: None,
        file_size: Some(4096),
        time_created: None,
        time_updated: Some(1700000200),
        tags: vec!["Campaign".into()],
        dependencies: vec![WorkshopDependency {
            workshop_id: dep_id,
            title: None,
            required: true,
        }],
        collection_children: Vec::new(),
        subscriptions: None,
        favorites: None,
        source: MetadataSource::SteamworksSdk,
        fetched_at: Utc::now(),
    });

    let app = Router::new().route(
        "/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
        post(|| async {
            Json(json!({
                "response": {
                    "publishedfiledetails": [
                        {
                            "publishedfileid": "501",
                            "result": 1,
                            "title": "Campaign Part 1",
                            "file_url": "https://cdn.example/501.vpk"
                        },
                        {
                            "publishedfileid": "503",
                            "result": 9
                        }
                    ]
                }
            }))
        }),
    );
    let base_url = start_router(app).await;

    let resolver = WorkshopResolver::new(
        vec![
            Arc::new(SteamBridgeProvider::new(sdk)),
            Arc::new(SteamWebApiProvider::with_base_url(
                base_url,
                Arc::new(MirrorRouter::empty()),
            )),
        ],
        SourceRoutingPolicy::default(),
    );

    let id_removed = WorkshopId::new(503).unwrap();
    let (outcomes, warnings) = resolver.fetch_items(&[id_1, id_removed]).await.unwrap();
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
    let catalog_app = Router::new().route(
        "/api/v1/items/batch",
        post(|| async {
            Json(json!({
                "items": [
                    {
                        "workshopId": "901",
                        "fileType": "item",
                        "status": "active",
                        "title": "Standalone Skin",
                        "fileUrl": "https://cdn.steamusercontent.com/ugc/901/skin.vpk",
                        "dependencies": [],
                        "source": "user_contribution",
                        "fetchedAt": "2026-11-21T00:00:00Z"
                    },
                    {
                        "workshopId": "902",
                        "fileType": "item",
                        "status": "active",
                        "title": "Current Catalog Item",
                        "fileUrl": "https://cdn.steamusercontent.com/ugc/902/item.vpk",
                        "dependencies": [],
                        "source": "catalog_server",
                        "fetchedAt": "2026-11-21T00:00:00Z"
                    }
                ],
                "missingIds": []
            }))
        }),
    );
    let catalog_url = start_router(catalog_app).await;

    // Unavailable SDK bridge: if resolver wrongly falls through for empty dependencies, it would emit a warning!
    let broken_sdk = Arc::new(MockSteamBridge::new(false));
    let resolver = WorkshopResolver::new(
        vec![
            Arc::new(CatalogBackendProvider::new(
                catalog_url,
                Arc::new(MirrorRouter::empty()),
            )),
            Arc::new(SteamBridgeProvider::new(broken_sdk)),
        ],
        SourceRoutingPolicy::default(),
    );

    let ids = [WorkshopId::new(901).unwrap(), WorkshopId::new(902).unwrap()];
    let (outcomes, warnings) = resolver.fetch_items(&ids).await.unwrap();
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
    let ok_app = Router::new().route(
        "/api/v1/items/search",
        get(move |Query(params): Query<HashMap<String, String>>| {
            let seen = Arc::clone(&seen_clone);
            async move {
                *seen.lock().unwrap() = params;
                Json(json!({
                    "items": [],
                    "total": 0,
                    "page": 1,
                    "pageSize": 30,
                    "source": "catalog_server"
                }))
            }
        }),
    );
    let ok_url = start_router(ok_app).await;
    let ok_resolver = WorkshopResolver::new(
        vec![Arc::new(CatalogBackendProvider::new(
            ok_url,
            Arc::new(MirrorRouter::empty()),
        ))],
        SourceRoutingPolicy::default(),
    );
    let (resp, warnings) = ok_resolver.search(&SearchQuery::default()).await.unwrap();
    assert!(warnings.is_empty());
    assert_eq!(resp.page, 1);
    assert_eq!(resp.page_size, 30);
    {
        let recorded = seen_query.lock().unwrap();
        assert_eq!(recorded.get("page").map(String::as_str), Some("1"));
        assert_eq!(recorded.get("pageSize").map(String::as_str), Some("30"));
    }

    let failing_app = Router::new().route(
        "/api/v1/items/search",
        get(|| async { (StatusCode::BAD_GATEWAY, "upstream unavailable") }),
    );
    let failing_url = start_router(failing_app).await;
    let failing_resolver = WorkshopResolver::new(
        vec![Arc::new(CatalogBackendProvider::new(
            failing_url,
            Arc::new(MirrorRouter::empty()),
        ))],
        SourceRoutingPolicy::default(),
    );
    let err = failing_resolver
        .search(&SearchQuery::default())
        .await
        .expect_err("502 response should fail search");
    assert!(
        matches!(err, WorkshopError::HttpStatus { status: 502, .. }),
        "expected HttpStatus 502 instead of Unsupported, got {err:?}"
    );

    let unsupported_resolver = WorkshopResolver::new(vec![], SourceRoutingPolicy::default());
    let err = unsupported_resolver
        .search(&SearchQuery::default())
        .await
        .expect_err("resolver with no search providers should be Unsupported");
    assert!(matches!(err, WorkshopError::Unsupported(_)));
}

#[tokio::test(start_paused = true)]
async fn catalog_backend_search_deadline_accommodates_steam_timeout_and_sqlite_fallback() {
    use l4a_core::workshop::providers::catalog_backend::SEARCH_TIMEOUT;

    // Combined server budget: 15s Steam + 2s local search queue wait + 5s SQLite fallback = 22s.
    let combined_server_budget = Duration::from_secs(15 + 2 + 5);
    assert!(
        SEARCH_TIMEOUT >= combined_server_budget + Duration::from_secs(5),
        "SEARCH_TIMEOUT ({SEARCH_TIMEOUT:?}) must exceed combined server budget plus transfer margin"
    );

    let fallback_app = Router::new().route(
        "/api/v1/items/search",
        get(|| async {
            // Simulate full 15s Steam timeout + 2s queue wait + 4.5s SQLite fallback (21.5s > old 20s timeout).
            tokio::time::sleep(Duration::from_millis(21_500)).await;
            let mut headers = HeaderMap::new();
            headers.insert(
                "x-l4a-search-mode",
                HeaderValue::from_static("catalog-fallback"),
            );
            (
                headers,
                Json(json!({
                    "items": [
                        {
                            "workshopId": "777001",
                            "fileType": "item",
                            "status": "active",
                            "title": "Recovered SQLite Fallback Item",
                            "tags": ["Campaigns"],
                            "dependencies": [],
                            "source": "catalog_server",
                            "fetchedAt": "2026-11-24T00:00:00Z"
                        }
                    ],
                    "total": 1,
                    "page": 1,
                    "pageSize": 30,
                    "source": "catalog_server"
                })),
            )
        }),
    );

    let url = start_router(fallback_app).await;
    let provider = CatalogBackendProvider::new(url, Arc::new(MirrorRouter::empty()));
    assert_eq!(provider.search_timeout(), SEARCH_TIMEOUT);

    let resp = provider
        .search(&SearchQuery {
            query: Some("Recovered".to_string()),
            ..SearchQuery::default()
        })
        .await
        .expect("21.5s server fallback must complete within desktop SEARCH_TIMEOUT");
    assert_eq!(resp.total, 1);
    assert_eq!(resp.items[0].workshop_id, WorkshopId(777001));
}

#[tokio::test]
async fn resolver_search_resolves_workshop_ids_and_links_via_sdk_and_web_api_without_catalog() {
    let sdk = Arc::new(MockSteamBridge::new(true));
    let item_id = WorkshopId::new(2814104912).unwrap();
    let dep_id = WorkshopId::new(2814105100).unwrap();
    sdk.insert_item(WorkshopItemRecord {
        workshop_id: item_id,
        file_type: WorkshopFileType::Item,
        status: WorkshopItemStatus::Active,
        title: "Chernobyl: Chapter One".into(),
        description: Some("SDK campaign".into()),
        creator_steam_id: None,
        creator_name: Some("ChernobylTeam".into()),
        preview_url: None,
        previews: Vec::new(),
        file_url: None,
        file_size: Some(8192),
        time_created: None,
        time_updated: Some(1700001000),
        tags: vec!["Campaigns".into()],
        dependencies: vec![WorkshopDependency {
            workshop_id: dep_id,
            title: None,
            required: true,
        }],
        collection_children: Vec::new(),
        subscriptions: Some(1200),
        favorites: None,
        source: MetadataSource::SteamworksSdk,
        fetched_at: Utc::now(),
    });

    let app = Router::new()
        .route(
            "/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
            post(|Form(params): Form<HashMap<String, String>>| async move {
                let id = params
                    .get("publishedfileids[0]")
                    .cloned()
                    .unwrap_or_default();
                if id == "2814104912" {
                    Json(json!({
                        "response": {
                            "publishedfiledetails": [{
                                "publishedfileid": "2814104912",
                                "result": 1,
                                "filetype": 0,
                                "title": "Chernobyl: Chapter One",
                                "file_url": "https://cdn.example/chernobyl.vpk",
                                "file_size": 8192,
                                "tags": [{"tag": "Campaigns"}]
                            }]
                        }
                    }))
                } else if id == "3499001245" {
                    Json(json!({
                        "response": {
                            "publishedfiledetails": [{
                                "publishedfileid": "3499001245",
                                "result": 1,
                                "filetype": 2,
                                "title": "Friday Coop Pack",
                                "tags": [{"tag": "Campaigns"}]
                            }]
                        }
                    }))
                } else {
                    Json(json!({
                        "response": {
                            "publishedfiledetails": [{
                                "publishedfileid": id,
                                "result": 9
                            }]
                        }
                    }))
                }
            }),
        )
        .route(
            "/ISteamRemoteStorage/GetCollectionDetails/v1/",
            post(|Form(params): Form<HashMap<String, String>>| async move {
                let id = params
                    .get("publishedfileids[0]")
                    .cloned()
                    .unwrap_or_default();
                if id == "3499001245" {
                    Json(json!({
                        "response": {
                            "collectiondetails": [{
                                "publishedfileid": "3499001245",
                                "result": 1,
                                "children": [
                                    {"publishedfileid": "2814104912"}
                                ]
                            }]
                        }
                    }))
                } else {
                    Json(json!({
                        "response": {
                            "collectiondetails": [{
                                "publishedfileid": id,
                                "result": 9
                            }]
                        }
                    }))
                }
            }),
        );
    let base_url = start_router(app).await;

    let resolver = WorkshopResolver::new(
        vec![
            Arc::new(SteamBridgeProvider::new(sdk)),
            Arc::new(SteamWebApiProvider::with_base_url(
                base_url.clone(),
                Arc::new(MirrorRouter::empty()),
            )),
        ],
        SourceRoutingPolicy::default(),
    );

    // Empty browse and plain keywords remain Unsupported without a search-capable Catalog provider
    assert!(matches!(
        resolver.search(&SearchQuery::default()).await,
        Err(WorkshopError::Unsupported(_))
    ));
    assert!(matches!(
        resolver
            .search(&SearchQuery {
                query: Some("chernobyl".into()),
                ..SearchQuery::default()
            })
            .await,
        Err(WorkshopError::Unsupported(_))
    ));

    // Direct IDs and Steam Workshop URLs resolve and enrich via SDK + Web API
    for raw_q in [
        "2814104912",
        "#2814104912",
        "0002814104912",
        "https://steamcommunity.com/sharedfiles/filedetails/?id=2814104912&searchtext=coop",
        "steamcommunity.com/workshop/filedetails/?id=2814104912",
        "steam://url/CommunityFilePage/2814104912/",
    ] {
        let (resp, _) = resolver
            .search(&SearchQuery {
                query: Some(raw_q.into()),
                ..SearchQuery::default()
            })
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

    // Collection link resolves with WorkshopFileType::Collection and child IDs populated
    let (col_resp, _) = resolver
        .search(&SearchQuery {
            query: Some("https://steamcommunity.com/sharedfiles/filedetails/?id=3499001245".into()),
            ..SearchQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(col_resp.total, 1);
    assert_eq!(col_resp.items[0].file_type, WorkshopFileType::Collection);
    assert_eq!(col_resp.items[0].collection_children, vec![item_id]);

    // Also falls back cleanly when a configured Catalog Server fails on a direct Workshop ID/link
    let broken_catalog = Router::new().route(
        "/api/v1/items/search",
        get(|| async { (StatusCode::BAD_GATEWAY, "catalog offline") }),
    );
    let broken_catalog_url = start_router(broken_catalog).await;
    let fallback_resolver = WorkshopResolver::new(
        vec![
            Arc::new(CatalogBackendProvider::new(
                broken_catalog_url,
                Arc::new(MirrorRouter::empty()),
            )),
            Arc::new(SteamWebApiProvider::with_base_url(
                base_url,
                Arc::new(MirrorRouter::empty()),
            )),
        ],
        SourceRoutingPolicy::default(),
    );
    let (fallback_resp, fallback_warnings) = fallback_resolver
        .search(&SearchQuery {
            query: Some("2814104912".into()),
            ..SearchQuery::default()
        })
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
    let private_id = WorkshopId::new(777000111).unwrap();
    sdk.insert_item(WorkshopItemRecord {
        workshop_id: private_id,
        file_type: WorkshopFileType::Item,
        status: WorkshopItemStatus::Active,
        title: "Friends-Only Coop Campaign".into(),
        description: Some("Visible via SDK".into()),
        creator_steam_id: None,
        creator_name: Some("FriendAuthor".into()),
        preview_url: None,
        previews: Vec::new(),
        file_url: None,
        file_size: Some(4096),
        time_created: None,
        time_updated: Some(1700002000),
        tags: vec!["Campaigns".into()],
        dependencies: Vec::new(),
        collection_children: Vec::new(),
        subscriptions: None,
        favorites: None,
        source: MetadataSource::SteamworksSdk,
        fetched_at: Utc::now(),
    });

    let seen_catalog_queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_catalog_clone = Arc::clone(&seen_catalog_queries);
    let catalog_app = Router::new()
        .route(
            "/api/v1/items/search",
            get(move |Query(params): Query<HashMap<String, String>>| {
                let seen = Arc::clone(&seen_catalog_clone);
                async move {
                    if let Some(q) = params.get("q") {
                        seen.lock().unwrap().push(q.clone());
                    }
                    // Public Catalog Server omits friends-only / unlisted items with 200 OK empty
                    Json(json!({
                        "items": [],
                        "total": 0,
                        "page": 1,
                        "pageSize": 24,
                        "source": "catalog_server"
                    }))
                }
            }),
        )
        .route(
            "/api/v1/items/batch",
            post(|| async {
                panic!(
                    "Catalog /api/v1/items/batch must not be re-queried during search supplement"
                );
                #[allow(unreachable_code)]
                Json(json!({ "items": [] }))
            }),
        );
    let catalog_url = start_router(catalog_app).await;

    let web_app = Router::new().route(
        "/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
        post(|Form(params): Form<HashMap<String, String>>| async move {
            let id = params
                .get("publishedfileids[0]")
                .cloned()
                .unwrap_or_default();
            if id == "400099999" {
                Json(json!({
                    "response": {
                        "publishedfiledetails": [{
                            "publishedfileid": "400099999",
                            "consumer_app_id": 4000,
                            "result": 1,
                            "title": "Garry's Mod Addon"
                        }]
                    }
                }))
            } else {
                Json(json!({
                    "response": {
                        "publishedfiledetails": [{
                            "publishedfileid": id,
                            "result": 9
                        }]
                    }
                }))
            }
        }),
    );
    let web_url = start_router(web_app).await;

    let resolver = WorkshopResolver::new(
        vec![
            Arc::new(CatalogBackendProvider::new(
                catalog_url,
                Arc::new(MirrorRouter::empty()),
            )),
            Arc::new(SteamBridgeProvider::new(sdk)),
            Arc::new(SteamWebApiProvider::with_base_url(
                web_url,
                Arc::new(MirrorRouter::empty()),
            )),
        ],
        SourceRoutingPolicy::default(),
    );

    // Schemeless URL is normalized to https:// for CatalogBackendProvider AND supplemented via SDK when Catalog returns 200 empty
    let (resp, _) = resolver
        .search(&SearchQuery {
            query: Some("steamcommunity.com/sharedfiles/filedetails/?id=777000111".into()),
            ..SearchQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(resp.total, 1);
    assert_eq!(resp.items[0].workshop_id, private_id);
    assert_eq!(resp.items[0].title, "Friends-Only Coop Campaign");
    assert_eq!(
        seen_catalog_queries.lock().unwrap().as_slice(),
        &["https://steamcommunity.com/sharedfiles/filedetails/?id=777000111".to_string()]
    );

    // Non-L4D2 Workshop items (consumer_app_id != 550) are filtered out as Removed rather than injected
    let (foreign_resp, _) = resolver
        .search(&SearchQuery {
            query: Some("400099999".into()),
            ..SearchQuery::default()
        })
        .await
        .unwrap();
    assert!(foreign_resp.items.is_empty());
    assert_eq!(foreign_resp.total, 0);

    // Tombstoned (Removed: result=9) direct ID returns Ok with empty items rather than Err
    let (removed_resp, _) = resolver
        .search(&SearchQuery {
            query: Some("999888777".into()),
            ..SearchQuery::default()
        })
        .await
        .unwrap();
    assert!(removed_resp.items.is_empty());
    assert_eq!(removed_resp.total, 0);

    // When all direct lookup providers fail with transport/HTTP errors (no tombstone), resolver surfaces Err without redundant GetCollectionDetails call
    let dead_web = Router::new()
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
        );
    let dead_web_url = start_router(dead_web).await;
    let failing_resolver = WorkshopResolver::new(
        vec![Arc::new(SteamWebApiProvider::with_base_url(
            dead_web_url,
            Arc::new(MirrorRouter::empty()),
        ))],
        SourceRoutingPolicy::default(),
    );
    assert!(matches!(
        failing_resolver
            .search(&SearchQuery {
                query: Some("2814104912".into()),
                ..SearchQuery::default()
            })
            .await,
        Err(WorkshopError::Provider(_))
    ));
}

#[tokio::test]
async fn catalog_backend_provider_forwards_explicit_search_source_and_omits_default() {
    let seen_sources = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
    let seen_clone = Arc::clone(&seen_sources);
    let app = Router::new().route(
        "/api/v1/items/search",
        get(move |Query(params): Query<HashMap<String, String>>| {
            let seen = Arc::clone(&seen_clone);
            async move {
                seen.lock().unwrap().push(params.get("source").cloned());
                Json(json!({
                    "items": [],
                    "total": 0,
                    "page": 1,
                    "pageSize": 24,
                    "source": "catalog_server"
                }))
            }
        }),
    );

    let url = start_router(app).await;
    let provider = CatalogBackendProvider::new(url, Arc::new(MirrorRouter::empty()));

    provider
        .search(&SearchQuery {
            query: Some("yama".into()),
            ..SearchQuery::default()
        })
        .await
        .unwrap();
    provider
        .search(&SearchQuery {
            query: Some("yama".into()),
            search_source: Some(SearchSource::Steam),
            ..SearchQuery::default()
        })
        .await
        .unwrap();
    provider
        .search(&SearchQuery {
            query: Some("yama".into()),
            search_source: Some(SearchSource::Catalog),
            ..SearchQuery::default()
        })
        .await
        .unwrap();

    assert_eq!(
        seen_sources.lock().unwrap().as_slice(),
        &[None, Some("steam".to_owned()), Some("catalog".to_owned())]
    );
}

#[tokio::test]
async fn resolver_search_respects_explicit_search_source_and_extracts_json_errors() {
    let sdk = Arc::new(MockSteamBridge::new(true));
    let steam_only_id = WorkshopId::new(888000111).unwrap();
    sdk.insert_item(WorkshopItemRecord {
        workshop_id: steam_only_id,
        file_type: WorkshopFileType::Item,
        status: WorkshopItemStatus::Active,
        title: "Steam Only Direct Item".into(),
        description: None,
        creator_steam_id: None,
        creator_name: None,
        preview_url: None,
        previews: Vec::new(),
        file_url: None,
        file_size: None,
        time_created: None,
        time_updated: None,
        tags: vec!["Campaigns".into()],
        dependencies: Vec::new(),
        collection_children: Vec::new(),
        subscriptions: None,
        favorites: None,
        source: MetadataSource::SteamworksSdk,
        fetched_at: Utc::now(),
    });

    // 1. Catalog returns 200 empty -> explicit Catalog source must NOT supplement from Steam SDK.
    let empty_catalog = Router::new().route(
        "/api/v1/items/search",
        get(|| async {
            Json(json!({
                "items": [],
                "total": 0,
                "page": 1,
                "pageSize": 24,
                "source": "catalog_server"
            }))
        }),
    );
    let empty_catalog_url = start_router(empty_catalog).await;
    let empty_resolver = WorkshopResolver::new(
        vec![
            Arc::new(CatalogBackendProvider::new(
                empty_catalog_url,
                Arc::new(MirrorRouter::empty()),
            )),
            Arc::new(SteamBridgeProvider::new(sdk.clone())),
        ],
        SourceRoutingPolicy::default(),
    );

    let (cat_resp, _) = empty_resolver
        .search(&SearchQuery {
            query: Some("#888000111".into()),
            search_source: Some(SearchSource::Catalog),
            ..SearchQuery::default()
        })
        .await
        .unwrap();
    assert!(
        cat_resp.items.is_empty(),
        "explicit SearchSource::Catalog must not supplement from Steam providers"
    );

    // 2. Catalog returns JSON 503/400 -> explicit Catalog, explicit Steam, and 4xx errors must NOT fall back to SDK,
    //    and JSON {"error": "..."} is unwrapped cleanly into WorkshopError::HttpStatus.body.
    let err_catalog = Router::new().route(
        "/api/v1/items/search",
        get(|Query(params): Query<HashMap<String, String>>| async move {
            match params.get("source").map(String::as_str) {
                Some("steam") => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({ "error": "Steam 搜索暂不可用" })),
                ),
                Some("catalog") => (
                    StatusCode::BAD_GATEWAY,
                    Json(json!({ "error": "Catalog 暂不可用" })),
                ),
                _ => (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "不支持该排序" })),
                ),
            }
        }),
    );
    let err_catalog_url = start_router(err_catalog).await;
    let err_resolver = WorkshopResolver::new(
        vec![
            Arc::new(CatalogBackendProvider::new(
                err_catalog_url,
                Arc::new(MirrorRouter::empty()),
            )),
            Arc::new(SteamBridgeProvider::new(sdk.clone())),
        ],
        SourceRoutingPolicy::default(),
    );

    let steam_err = err_resolver
        .search(&SearchQuery {
            query: Some("#888000111".into()),
            search_source: Some(SearchSource::Steam),
            ..SearchQuery::default()
        })
        .await
        .expect_err("explicit Steam 503 must surface instead of falling back");
    assert!(
        matches!(
            steam_err,
            WorkshopError::HttpStatus { status: 503, ref body } if body == "Steam 搜索暂不可用"
        ),
        "unexpected steam_err: {steam_err:?}"
    );

    let catalog_err = err_resolver
        .search(&SearchQuery {
            query: Some("#888000111".into()),
            search_source: Some(SearchSource::Catalog),
            ..SearchQuery::default()
        })
        .await
        .expect_err("explicit Catalog 502 must surface instead of falling back to Steam");
    assert!(
        matches!(
            catalog_err,
            WorkshopError::HttpStatus { status: 502, ref body } if body == "Catalog 暂不可用"
        ),
        "unexpected catalog_err: {catalog_err:?}"
    );

    let bad_req_err = err_resolver
        .search(&SearchQuery {
            query: Some("#888000111".into()),
            ..SearchQuery::default()
        })
        .await
        .expect_err("400 validation error must surface instead of falling back");
    assert!(
        matches!(
            bad_req_err,
            WorkshopError::HttpStatus { status: 400, ref body } if body == "不支持该排序"
        ),
        "unexpected bad_req_err: {bad_req_err:?}"
    );

    // 3. Without a search-capable catalog provider, explicit Catalog returns Unsupported even for direct IDs,
    //    while explicit Steam can still resolve direct IDs via SDK.
    let sdk_only = WorkshopResolver::new(
        vec![Arc::new(SteamBridgeProvider::new(sdk))],
        SourceRoutingPolicy::default(),
    );
    assert!(matches!(
        sdk_only
            .search(&SearchQuery {
                query: Some("#888000111".into()),
                search_source: Some(SearchSource::Catalog),
                ..SearchQuery::default()
            })
            .await,
        Err(WorkshopError::Unsupported(_))
    ));
    let (sdk_steam_resp, _) = sdk_only
        .search(&SearchQuery {
            query: Some("#888000111".into()),
            search_source: Some(SearchSource::Steam),
            ..SearchQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(sdk_steam_resp.total, 1);
    assert_eq!(sdk_steam_resp.items[0].workshop_id, steam_only_id);
}
