use super::steam_fetch::{CachedSteamPage, SharedSteamPage, MAX_SEARCH_CACHE_ENTRIES};
use super::types::SteamFetchCtx;
use super::*;
use crate::db::{CatalogIndexPolicy, QueryAbortedError};
use crate::upstream::{
    SteamSearchRequest, SteamSearchTarget, WorkshopObservation, WorkshopQueryPage,
    MATCHING_FILE_TYPE_ITEMS, QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
    QUERY_TYPE_RANKED_BY_PUBLICATION_DATE, QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
    QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS, QUERY_TYPE_RANKED_BY_TREND,
    QUERY_TYPE_RANKED_BY_VOTE,
};
use axum::{
    body::{to_bytes, Body},
    http::{header::AUTHORIZATION, Request, StatusCode},
    response::Response,
};
use chrono::Utc;
use l4a_protocol::{
    MetadataSource, SearchResponse, SearchSource, WorkshopFetchOutcome, WorkshopFileType,
    WorkshopItemRecord, WorkshopItemStatus,
};
use serde::de::DeserializeOwned;
use tokio::sync::OnceCell;
use tower::ServiceExt;

async fn oneshot_get(app: &axum::Router, uri: &str, bearer: Option<&str>) -> Response {
    let mut req = Request::builder().uri(uri);
    if let Some(token) = bearer {
        req = req.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    app.clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn oneshot_json<T: DeserializeOwned>(app: &axum::Router, uri: &str) -> (StatusCode, T) {
    let resp = oneshot_get(app, uri, None).await;
    let status = resp.status();
    let body = to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[test]
fn resolves_steam_language_from_query_accept_header_and_default() {
    assert_eq!(parse_steam_language_tag("en"), Some(0));
    assert_eq!(parse_steam_language_tag("en-US"), Some(0));
    assert_eq!(parse_steam_language_tag("en-HK"), Some(0));
    assert_eq!(parse_steam_language_tag("en-TW"), Some(0));
    assert_eq!(parse_steam_language_tag("pt-MO"), Some(11));
    assert_eq!(parse_steam_language_tag("zh"), Some(6));
    assert_eq!(parse_steam_language_tag("zh-CN"), Some(6));
    assert_eq!(parse_steam_language_tag("zh-Hans-HK"), Some(6));
    assert_eq!(parse_steam_language_tag("schinese"), Some(6));
    assert_eq!(parse_steam_language_tag("zh-TW"), Some(7));
    assert_eq!(parse_steam_language_tag("zh-Hant"), Some(7));
    assert_eq!(parse_steam_language_tag("zh-Hant-US"), Some(7));
    assert_eq!(parse_steam_language_tag("zh_HK"), Some(7));
    assert_eq!(parse_steam_language_tag("tchinese"), Some(7));
    assert_eq!(parse_steam_language_tag("ja"), Some(10));
    assert_eq!(parse_steam_language_tag("ko"), Some(4));
    assert_eq!(parse_steam_language_tag("ru"), Some(8));
    assert_eq!(parse_steam_language_tag("pt-BR"), Some(22));
    assert_eq!(parse_steam_language_tag("es-419"), Some(27));
    assert_eq!(parse_steam_language_tag("uk"), Some(26));
    assert_eq!(parse_steam_language_tag("ukrainian"), Some(26));
    assert_eq!(resolve_steam_language(Some("uk-UA"), None, "english"), 26);
    assert_eq!(
        resolve_steam_language(None, Some("uk-UA,en;q=0.8"), "english"),
        26
    );

    assert_eq!(
        resolve_steam_language(Some("zh-CN"), Some("en-US,en;q=0.9"), "english"),
        6
    );
    assert_eq!(
        resolve_steam_language(None, Some("en-US;q=0.5, zh-TW;q=0.9, ja;q=0.8"), "english"),
        7
    );
    assert_eq!(
        resolve_steam_language(None, Some("xx-INVALID"), "schinese"),
        6
    );
    assert_eq!(resolve_steam_language(None, None, "unknown"), 0);
}

#[test]
fn maps_search_targets_and_sort_plans() {
    assert_eq!(SearchTarget::parse_lenient(None).to_steam(), None);
    assert_eq!(SearchTarget::parse_lenient(Some("all")).to_steam(), None);
    assert_eq!(
        SearchTarget::parse_lenient(Some("title")).to_steam(),
        Some(SteamSearchTarget::Title)
    );
    assert_eq!(
        SearchTarget::parse_lenient(Some("1")).to_steam(),
        Some(SteamSearchTarget::Title)
    );
    assert_eq!(
        SearchTarget::parse_lenient(Some("description")).to_steam(),
        Some(SteamSearchTarget::Description)
    );
    assert_eq!(
        SearchTarget::parse_lenient(Some("2")).to_steam(),
        Some(SteamSearchTarget::Description)
    );

    let text_rel = SearchSort::parse_lenient(None).steam_plan(true);
    assert_eq!(text_rel.query_type, QUERY_TYPE_RANKED_BY_TEXT_SEARCH);
    assert_eq!(text_rel.days, None);

    let browse_rel = SearchSort::parse_lenient(None).steam_plan(false);
    assert_eq!(
        browse_rel.query_type,
        QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS
    );

    let trend = SearchSort::parse_lenient(Some("trend")).steam_plan(true);
    assert_eq!(trend.query_type, QUERY_TYPE_RANKED_BY_TREND);
    assert_eq!(trend.days, Some(7));

    let toprated = SearchSort::parse_lenient(Some("toprated")).steam_plan(false);
    assert_eq!(toprated.query_type, QUERY_TYPE_RANKED_BY_VOTE);

    let updated = SearchSort::parse_lenient(Some("updated")).steam_plan(true);
    assert_eq!(updated.query_type, QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE);

    let newest = SearchSort::parse_lenient(Some("newest")).steam_plan(false);
    assert_eq!(newest.query_type, QUERY_TYPE_RANKED_BY_PUBLICATION_DATE);
}

fn unit_sample_item(id: u64, title: &str) -> WorkshopItemRecord {
    WorkshopItemRecord {
        description: Some(format!("Description for {title}")),
        file_url: Some(format!("https://cdn.steamusercontent.com/ugc/{id}.vpk")),
        file_size: Some(1024),
        tags: vec!["Campaigns".to_string()],
        favorites: Some(10),
        ..crate::test_sample_item(id, WorkshopItemStatus::Active, title)
    }
}

#[tokio::test]
async fn search_warming_waits_for_a_reader_without_reserving_the_writer() {
    use std::future::{poll_fn, Future};
    use std::task::Poll;

    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let reader = repo.read_gate().acquire().await.unwrap();
    let item = unit_sample_item(7_900, "Warm cache test");
    let wid = item.workshop_id;
    let mut warming = Box::pin(repo.warm_search_results(
        vec![WorkshopFetchOutcome::Found { item }.into()],
        CatalogIndexPolicy::RefreshUnindexedCache,
        repo.search_restriction_generation(),
    ));
    let waiting = poll_fn(|cx| Poll::Ready(warming.as_mut().poll(cx).is_pending())).await;
    assert!(waiting);

    tokio::time::timeout(
        Duration::from_secs(2),
        repo.write_async(|repo| repo.set_sync_state("test_write", "complete")),
    )
    .await
    .unwrap()
    .unwrap();
    drop(reader);
    warming.await.unwrap();
    assert!(repo.get_item(wid).unwrap().is_some());
}

#[tokio::test]
async fn cached_steam_page_hit_does_not_retrigger_cache_warming() {
    use crate::config::CatalogConfig;
    use crate::upstream::MockWorkshopUpstream;

    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let config_store = Arc::new(CatalogConfigStore::new(None, CatalogConfig::default()));
    let upstream = Arc::new(MockWorkshopUpstream::new());
    upstream.insert_search_page(
        SteamSearchRequest {
            query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            file_type: MATCHING_FILE_TYPE_ITEMS,
            page: 1,
            num_per_page: 30,
            search_text: Some("WarmOnce".to_string()),
            required_tags: Vec::new(),
            language: 0,
            days: None,
            search_text_target: None,
        },
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: unit_sample_item(7901, "WarmOnce Map"),
            })],
        },
    );

    let svc = Arc::new(CatalogSearchService::new(
        config_store,
        repo.clone(),
        upstream.clone(),
    ));
    let query = SearchQuery {
        query: Some("WarmOnce".to_string()),
        language: Some("en".to_string()),
        ..Default::default()
    };

    let first = svc.search(&query, None).await.unwrap();
    assert_eq!(first.mode, SearchExecutionMode::Steam);
    assert_eq!(first.response.total, 1);

    tokio::time::timeout(Duration::from_secs(2), async {
        while repo.get_item(WorkshopId(7901)).unwrap().is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    repo.with_transaction(|tx| {
        tx.execute("DELETE FROM workshop_items WHERE workshop_id = 7901", [])?;
        Ok(())
    })
    .unwrap();

    let second = svc.search(&query, None).await.unwrap();
    assert_eq!(second.response.total, 1);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(repo.get_item(WorkshopId(7901)).unwrap().is_none());
    assert_eq!(upstream.recorded_searches().len(), 1);
}

#[test]
fn insert_only_cache_skips_existing_rows_atomically() {
    let repo = ServerRepo::open_in_memory().unwrap();
    let mut canonical = unit_sample_item(7902, "English Canonical");
    canonical.description = Some("Full English Description".to_string());
    repo.upsert_item(&canonical, false, true).unwrap();

    let mut localized = unit_sample_item(7902, "中文译名");
    localized.fetched_at = Utc::now() + chrono::Duration::seconds(60);
    let fresh = unit_sample_item(7903, "新入库条目");

    repo.apply_upstream_outcomes_with_policy(
        &[
            WorkshopObservation::from(WorkshopFetchOutcome::Found { item: localized }),
            WorkshopObservation::from(WorkshopFetchOutcome::Found { item: fresh }),
        ],
        CatalogIndexPolicy::InsertOnlyCache,
    )
    .unwrap();

    let kept = repo.get_item(WorkshopId(7902)).unwrap().unwrap();
    assert_eq!(kept.record.title, "English Canonical");
    assert!(kept.is_in_public_catalog());

    let inserted = repo.get_item(WorkshopId(7903)).unwrap().unwrap();
    assert_eq!(inserted.record.title, "新入库条目");
    assert!(!inserted.is_in_public_catalog());
}

#[tokio::test]
async fn evicting_search_restrictions_invalidates_cached_pages_and_queued_warming() {
    use crate::config::CatalogConfig;
    use crate::db::MAX_NEGATIVE_CACHE_ENTRIES;
    use crate::upstream::MockWorkshopUpstream;

    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let mut cfg = CatalogConfig::default();
    cfg.search.cache_steam_results = false;
    let config_store = Arc::new(CatalogConfigStore::new(None, cfg));
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let svc = Arc::new(CatalogSearchService::new(
        config_store,
        repo.clone(),
        upstream.clone(),
    ));
    let now = Utc::now();
    let mut item = unit_sample_item(80000, "Once visible item");
    item.fetched_at = now - chrono::Duration::seconds(2);
    let wid = item.workshop_id;
    let public: WorkshopObservation = WorkshopFetchOutcome::Found { item }.into();
    let private: WorkshopObservation = WorkshopFetchOutcome::PrivateOrUnavailable {
        workshop_id: wid,
        source: MetadataSource::SteamKit,
        observed_at: now - chrono::Duration::seconds(1),
        reason: None,
    }
    .into();
    let query = SearchQuery {
        query: Some("Once visible".into()),
        ..Default::default()
    };
    let request = SteamSearchRequest {
        query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
        file_type: MATCHING_FILE_TYPE_ITEMS,
        page: 1,
        num_per_page: query.page_size,
        search_text: query.query.clone(),
        required_tags: Vec::new(),
        language: 0,
        days: None,
        search_text_target: None,
    };
    upstream.insert_search_page(
        request.clone(),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![public.clone()],
        },
    );
    let generation = repo.search_restriction_generation();
    assert_eq!(
        svc.search(&query, None).await.unwrap().response.items.len(),
        1
    );
    repo.apply_upstream_outcomes(std::slice::from_ref(&private))
        .unwrap();
    assert!(svc
        .search(&query, None)
        .await
        .unwrap()
        .response
        .items
        .is_empty());
    assert_eq!(upstream.recorded_searches().len(), 1);

    let misses: Vec<_> = (1..=MAX_NEGATIVE_CACHE_ENTRIES)
        .map(|id| {
            WorkshopFetchOutcome::Removed {
                workshop_id: WorkshopId(id as u64),
                source: MetadataSource::SteamKit,
                observed_at: now,
                reason: None,
            }
            .into()
        })
        .collect();
    repo.apply_upstream_outcomes(&misses).unwrap();
    assert!(!repo.has_fresh_search_restriction(wid, 60));
    assert!(repo.get_item(wid).unwrap().is_none());
    repo.warm_search_results(
        vec![public],
        CatalogIndexPolicy::RefreshUnindexedCache,
        generation,
    )
    .await
    .unwrap();
    assert!(repo.get_item(wid).unwrap().is_none());

    upstream.insert_search_page(
        request,
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![private],
        },
    );
    assert!(svc
        .search(&query, None)
        .await
        .unwrap()
        .response
        .items
        .is_empty());
    assert_eq!(upstream.recorded_searches().len(), 2);
}

#[tokio::test]
async fn abandoned_queued_steam_search_skips_upstream_rpc() {
    use crate::config::CatalogConfig;
    use crate::upstream::MockWorkshopUpstream;

    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let mut cfg = CatalogConfig::default();
    cfg.steam.request_concurrency = 1;
    cfg.search.cache_ttl_secs = 0;
    let config_store = Arc::new(CatalogConfigStore::new(None, cfg));
    let mock = Arc::new(MockWorkshopUpstream::new());
    for (idx, kw) in ["HoldSlot", "DropWhileQueued", "StillWaiting"]
        .into_iter()
        .enumerate()
    {
        mock.insert_search_page(
            SteamSearchRequest {
                query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
                file_type: MATCHING_FILE_TYPE_ITEMS,
                page: 1,
                num_per_page: 30,
                search_text: Some(kw.to_string()),
                required_tags: Vec::new(),
                language: 0,
                days: None,
                search_text_target: None,
            },
            WorkshopQueryPage {
                total: 1,
                next_cursor: None,
                outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                    item: unit_sample_item(8200 + idx as u64, kw),
                })],
            },
        );
    }

    let (hold_entered, hold_release) = mock.gate_search_keyword("HoldSlot");
    let svc = Arc::new(CatalogSearchService::new(config_store, repo, mock.clone()));

    let make_query = |kw: &str| SearchQuery {
        query: Some(kw.to_string()),
        language: Some("en".to_string()),
        ..Default::default()
    };

    let svc1 = Arc::clone(&svc);
    let q1 = make_query("HoldSlot");
    let hold_task = tokio::spawn(async move { svc1.search(&q1, None).await.unwrap() });
    hold_entered.notified().await;

    let svc2 = Arc::clone(&svc);
    let q2 = make_query("DropWhileQueued");
    let drop_task = tokio::spawn(async move { svc2.search(&q2, None).await });

    let svc3 = Arc::clone(&svc);
    let q3 = make_query("StillWaiting");
    let wait_task = tokio::spawn(async move { svc3.search(&q3, None).await.unwrap() });

    tokio::time::timeout(Duration::from_secs(2), async {
        while svc.inflight_pages.len().await != 3 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();

    drop_task.abort();
    let _ = drop_task.await;
    tokio::task::yield_now().await;

    hold_release.notify_one();
    let out1 = hold_task.await.unwrap();
    let out3 = wait_task.await.unwrap();
    assert_eq!(out1.mode, SearchExecutionMode::Steam);
    assert_eq!(out3.mode, SearchExecutionMode::Steam);

    tokio::time::timeout(Duration::from_secs(2), async {
        while !svc.inflight_pages.is_empty().await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();

    let keywords: Vec<Option<String>> = mock
        .recorded_searches()
        .into_iter()
        .map(|r| r.search_text)
        .collect();
    assert!(keywords.contains(&Some("HoldSlot".to_string())));
    assert!(keywords.contains(&Some("StillWaiting".to_string())));
    assert!(
        !keywords.contains(&Some("DropWhileQueued".to_string())),
        "abandoned search should not have sent an upstream RPC: {keywords:?}"
    );
}

#[tokio::test]
async fn local_search_bulkhead_sheds_overload_fast_while_steam_stays_independent() {
    use crate::config::CatalogConfig;
    use crate::upstream::MockWorkshopUpstream;
    use crate::{build_router, ServerState};

    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
    repo.upsert_item(&unit_sample_item(8301, "Saturated Local"), false, true)
        .unwrap();

    let test_password = crate::auth::generate_token();
    let mut cfg = CatalogConfig::default();
    cfg.admin.password = test_password.clone();
    let config_store = Arc::new(CatalogConfigStore::new(None, cfg));
    let upstream = Arc::new(MockWorkshopUpstream::new());
    upstream.insert_search_page(
        SteamSearchRequest {
            query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            file_type: MATCHING_FILE_TYPE_ITEMS,
            page: 1,
            num_per_page: 30,
            search_text: Some("SteamSurvives".to_string()),
            required_tags: Vec::new(),
            language: 0,
            days: None,
            search_text_target: None,
        },
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: unit_sample_item(8302, "SteamSurvives Map"),
            })],
        },
    );

    let mut svc = CatalogSearchService::new(config_store.clone(), repo.clone(), upstream.clone());
    svc.local_search_queue_wait = Duration::from_millis(50);
    svc.local_search_timeout = Duration::from_millis(200);
    let svc = Arc::new(svc);

    let mut held = Vec::new();
    let total_permits = svc.local_search_gate.available_permits();
    for _ in 0..total_permits {
        held.push(svc.local_search_gate.try_acquire().unwrap());
    }

    // 1. Local catalog search fails fast with QueryAbortedError::Busy instead of hanging.
    let started = Instant::now();
    let err = svc
        .search(
            &SearchQuery {
                query: Some("Saturated".to_string()),
                sort: Some("title".to_string()),
                ..Default::default()
            },
            None,
        )
        .await
        .expect_err("saturated local search should return Busy");
    assert_eq!(
        err.downcast_ref::<QueryAbortedError>(),
        Some(&QueryAbortedError::Busy)
    );
    assert!(started.elapsed() < Duration::from_millis(1500));

    // 2. Pure Steam search does not depend on local FTS5 bulkhead permits at all.
    let steam = svc
        .search(
            &SearchQuery {
                query: Some("SteamSurvives".to_string()),
                language: Some("en".to_string()),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(steam.mode, SearchExecutionMode::Steam);
    assert_eq!(steam.response.total, 1);
    assert_eq!(steam.response.items[0].workshop_id, WorkshopId(8302));

    // 3. HTTP layer returns 503 for saturated public catalog search while admin search, /health & /items stay 200.
    let mut state =
        ServerState::with_components(config_store.clone(), repo.clone(), upstream.clone());
    let admin_token = state.auth.login("admin", &test_password).unwrap().token;
    state.search = Arc::clone(&svc);
    let app = build_router(state);

    assert_eq!(
        oneshot_get(
            &app,
            "/api/v1/items/search?q=Saturated&source=catalog",
            None
        )
        .await
        .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        oneshot_get(
            &app,
            "/api/v1/admin/items/search?q=Saturated",
            Some(&admin_token)
        )
        .await
        .status(),
        StatusCode::OK
    );

    let (admin_entered_tx, admin_entered_rx) = tokio::sync::oneshot::channel();
    let (admin_release_tx, admin_release_rx) = tokio::sync::oneshot::channel();
    let repo_for_admin_hold = Arc::clone(&repo);
    let held_admin = tokio::spawn(async move {
        repo_for_admin_hold
            .read_admin_async(move |_r| {
                let _ = admin_entered_tx.send(());
                let _ = admin_release_rx.blocking_recv();
                Ok(())
            })
            .await
    });
    admin_entered_rx.await.unwrap();

    assert_eq!(
        oneshot_get(
            &app,
            "/api/v1/admin/items/search?q=Saturated",
            Some(&admin_token)
        )
        .await
        .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    let _ = admin_release_tx.send(());
    held_admin.await.unwrap().unwrap();

    assert_eq!(
        oneshot_get(&app, "/api/v1/health", None).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        oneshot_get(&app, "/api/v1/items/8301", None).await.status(),
        StatusCode::OK
    );

    drop(held);

    // 4. Execution timeout also maps cleanly to HTTP 503.
    let timeout_repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let (lock_entered_tx, lock_entered_rx) = std::sync::mpsc::channel();
    let (lock_release_tx, lock_release_rx) = std::sync::mpsc::channel();
    let repo_for_lock = Arc::clone(&timeout_repo);
    let blocker = std::thread::spawn(move || {
        repo_for_lock
            .with_transaction(|_| {
                let _ = lock_entered_tx.send(());
                let _ = lock_release_rx.recv();
                Ok(())
            })
            .unwrap();
    });
    lock_entered_rx.recv().unwrap();

    let mut timeout_svc =
        CatalogSearchService::new(config_store.clone(), timeout_repo.clone(), upstream.clone());
    timeout_svc.local_search_timeout = Duration::from_millis(30);
    let mut timeout_state = ServerState::with_components(config_store, timeout_repo, upstream);
    timeout_state.search = Arc::new(timeout_svc);
    let timeout_app = build_router(timeout_state);
    assert_eq!(
        oneshot_get(
            &timeout_app,
            "/api/v1/items/search?q=Saturated&source=catalog",
            None
        )
        .await
        .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    let _ = lock_release_tx.send(());
    blocker.join().unwrap();
}

#[tokio::test]
async fn visibility_write_gate_bounds_pending_sqlite_writes_and_fails_closed() {
    use crate::config::CatalogConfig;
    use crate::upstream::MockWorkshopUpstream;
    use crate::{build_router, ServerState};

    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
    repo.upsert_item(
        &unit_sample_item(8401, "ShouldNotLeakWhenUnverified"),
        false,
        true,
    )
    .unwrap();

    let config_store = Arc::new(CatalogConfigStore::new(None, CatalogConfig::default()));
    let upstream = Arc::new(MockWorkshopUpstream::new());
    for idx in 0..8u32 {
        let mut unlisted = unit_sample_item(8401, "ShouldNotLeakWhenUnverified");
        unlisted.time_updated = Some(1_700_000_500 + i64::from(idx));
        upstream.insert_search_page(
            SteamSearchRequest {
                query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
                file_type: MATCHING_FILE_TYPE_ITEMS,
                page: 1,
                num_per_page: 30,
                search_text: Some(format!("ShouldNotLeak_{idx}")),
                required_tags: Vec::new(),
                language: 0,
                days: None,
                search_text_target: None,
            },
            WorkshopQueryPage {
                total: 1,
                next_cursor: None,
                outcomes: vec![WorkshopObservation {
                    outcome: WorkshopFetchOutcome::Found { item: unlisted },
                    listed: false,
                    consumer_appid: Some(550),
                }],
            },
        );
    }

    let mut svc = CatalogSearchService::new(config_store.clone(), repo.clone(), upstream.clone());
    svc.visibility_write_queue_wait = Duration::from_millis(40);
    svc.visibility_write_timeout = Duration::from_millis(80);
    let svc = Arc::new(svc);
    let mut state =
        ServerState::with_components(config_store.clone(), repo.clone(), upstream.clone());
    state.search = Arc::clone(&svc);
    let app = build_router(state);

    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let repo_for_writer = Arc::clone(&repo);
    let writer_holder = std::thread::spawn(move || {
        repo_for_writer
            .with_transaction(|_| {
                let _ = locked_tx.send(());
                let _ = release_rx.recv();
                Ok(())
            })
            .unwrap();
    });
    locked_rx.recv().unwrap();

    let mut tasks = Vec::new();
    for idx in 0..8u32 {
        let app_clone = app.clone();
        tasks.push(tokio::spawn(async move {
            oneshot_get(
                &app_clone,
                &format!("/api/v1/items/search?q=ShouldNotLeak_{idx}"),
                None,
            )
            .await
        }));
    }

    let read_started = Instant::now();
    assert_eq!(
        oneshot_get(&app, "/api/v1/health", None).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        oneshot_get(&app, "/api/v1/items/8401", None).await.status(),
        StatusCode::OK
    );
    assert!(read_started.elapsed() < Duration::from_secs(2));

    for task in tasks {
        assert_eq!(
            task.await.unwrap().status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    assert!(svc.visibility_write_gate.available_permits() <= MAX_CONCURRENT_VISIBILITY_WRITES);

    let _ = release_tx.send(());
    writer_holder.join().unwrap();

    let wait_recover = Instant::now();
    while svc.visibility_write_gate.available_permits() < MAX_CONCURRENT_VISIBILITY_WRITES {
        assert!(wait_recover.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        repo.get_item(WorkshopId(8401)).unwrap().unwrap().is_listed,
        Some(false)
    );

    assert_eq!(
        oneshot_get(&app, "/api/v1/items/search?q=ShouldNotLeak_0", None)
            .await
            .status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn hash_prefixed_id_and_schemeless_steam_url_resolve_untyped_exact_collections() {
    use crate::config::CatalogConfig;
    use crate::upstream::MockWorkshopUpstream;
    use crate::{build_router, ServerState};

    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
    let mut short_collection = unit_sample_item(42, "Short ID Coop Collection");
    short_collection.file_type = WorkshopFileType::Collection;
    repo.upsert_item(&short_collection, false, true).unwrap();

    let mut cfg = CatalogConfig::default();
    cfg.search.default_source = SearchSource::Catalog;
    let config_store = Arc::new(CatalogConfigStore::new(None, cfg));
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state = ServerState::with_components(config_store, repo, upstream);
    let app = build_router(state);

    for uri in [
        "/api/v1/items/search?q=%2342",
        "/api/v1/items/search?q=steamcommunity.com/sharedfiles/filedetails/?id=42",
    ] {
        let (status, parsed): (_, SearchResponse) = oneshot_json(&app, uri).await;
        assert_eq!(status, StatusCode::OK, "uri={uri}");
        assert_eq!(parsed.total, 1, "uri={uri}");
        assert_eq!(parsed.items[0].workshop_id, WorkshopId(42));
        assert_eq!(parsed.items[0].file_type, WorkshopFileType::Collection);
    }

    let (status, filtered): (_, SearchResponse) =
        oneshot_json(&app, "/api/v1/items/search?q=%2342&fileType=item").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(filtered.total, 0);

    assert_eq!(
        oneshot_get(&app, "/api/v1/items/search?q=%230", None)
            .await
            .status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn moka_page_cache_bounds_capacity_expires_stale_and_guards_invalidation() {
    use crate::config::CatalogConfig;
    use crate::upstream::MockWorkshopUpstream;

    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let svc = CatalogSearchService::new(
        Arc::new(CatalogConfigStore::new(None, CatalogConfig::default())),
        repo.clone(),
        Arc::new(MockWorkshopUpstream::new()),
    );
    let gen0 = repo.search_restriction_generation();
    let make_req = |kw: &str| SteamSearchRequest {
        query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
        file_type: MATCHING_FILE_TYPE_ITEMS,
        page: 1,
        num_per_page: 30,
        search_text: Some(kw.to_owned()),
        required_tags: Vec::new(),
        language: 0,
        days: None,
        search_text_target: None,
    };
    let make_page = |total, restriction_generation| {
        Arc::new(SharedSteamPage {
            raw: WorkshopQueryPage {
                total,
                next_cursor: None,
                outcomes: Vec::new(),
            },
            restriction_generation,
            restrictions_outcome: OnceCell::new(),
        })
    };
    let make_ctx = |cache_ttl| SteamFetchCtx {
        app_id: 550,
        cache_ttl,
        steam_timeout: Duration::from_secs(4),
        deadline: Instant::now() + Duration::from_secs(4),
        cache_steam_results: true,
        restriction_generation: gen0,
    };

    for idx in 0..(MAX_SEARCH_CACHE_ENTRIES + 64) {
        svc.page_cache.insert(
            make_req(&format!("cap_{idx}")),
            CachedSteamPage {
                page: make_page(idx, gen0),
                cached_at: Instant::now(),
            },
        );
    }
    svc.page_cache.run_pending_tasks();
    assert!(svc.page_cache.entry_count() <= MAX_SEARCH_CACHE_ENTRIES);

    let stale_req = make_req("stale");
    svc.page_cache.insert(
        stale_req.clone(),
        CachedSteamPage {
            page: make_page(1, gen0),
            cached_at: Instant::now() - Duration::from_secs(10),
        },
    );
    assert!(svc
        .lookup_cached_page(&stale_req, make_ctx(Duration::ZERO))
        .is_none());
    assert!(svc
        .lookup_cached_page(&stale_req, make_ctx(Duration::from_secs(60)))
        .is_some());
    assert!(svc
        .lookup_cached_page(&stale_req, make_ctx(Duration::from_secs(5)))
        .is_none());
    assert!(!svc.page_cache.contains_key(&stale_req));

    svc.page_cache.insert(
        stale_req.clone(),
        CachedSteamPage {
            page: make_page(2, gen0.wrapping_add(1)),
            cached_at: Instant::now(),
        },
    );
    assert!(svc
        .lookup_cached_page(&stale_req, make_ctx(Duration::from_secs(60)))
        .is_none());
    assert!(!svc.page_cache.contains_key(&stale_req));

    let ptr_req = make_req("ptr_guard");
    let (old_page, new_page) = (make_page(10, gen0), make_page(20, gen0));
    svc.page_cache.insert(
        ptr_req.clone(),
        CachedSteamPage {
            page: Arc::clone(&new_page),
            cached_at: Instant::now(),
        },
    );
    svc.invalidate_cached_page_if_same(&ptr_req, &old_page);
    let kept = svc
        .lookup_cached_page(&ptr_req, make_ctx(Duration::from_secs(60)))
        .unwrap();
    assert!(Arc::ptr_eq(&kept, &new_page));
    svc.invalidate_cached_page_if_same(&ptr_req, &new_page);
    assert!(!svc.page_cache.contains_key(&ptr_req));
}

#[tokio::test]
async fn explicit_steam_is_strict_while_default_steam_falls_back_to_catalog() {
    use crate::config::CatalogConfig;
    use crate::upstream::MockWorkshopUpstream;

    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    repo.upsert_item(&unit_sample_item(8501, "Fallback Map"), false, true)
        .unwrap();

    let config_store = Arc::new(CatalogConfigStore::new(None, CatalogConfig::default()));
    let upstream = Arc::new(MockWorkshopUpstream::new());
    upstream.set_fail_searches(true);
    let svc = Arc::new(CatalogSearchService::new(
        config_store.clone(),
        repo.clone(),
        upstream.clone(),
    ));

    // 1. Omitted source (default = steam) falls back to catalog when Steam fails.
    let default_fallback = svc
        .search(
            &SearchQuery {
                query: Some("Fallback".to_string()),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(default_fallback.mode, SearchExecutionMode::CatalogFallback);
    assert_eq!(default_fallback.response.items.len(), 1);
    assert_eq!(
        default_fallback.response.items[0].workshop_id,
        WorkshopId(8501)
    );

    // 2. Explicit source = steam returns SteamUnavailable instead of falling back.
    let strict_err = svc
        .search(
            &SearchQuery {
                query: Some("Fallback".to_string()),
                search_source: Some(SearchSource::Steam),
                ..Default::default()
            },
            None,
        )
        .await
        .expect_err("explicit steam should fail without fallback");
    assert!(matches!(
        strict_err.downcast_ref::<SearchServiceError>(),
        Some(SearchServiceError::SteamUnavailable(_))
    ));

    // 3. Explicit source = steam rejects catalog-only sorts (title, updated_asc) and non-active status.
    for bad_query in [
        SearchQuery {
            sort: Some("title".to_string()),
            search_source: Some(SearchSource::Steam),
            ..Default::default()
        },
        SearchQuery {
            sort: Some("updated_asc".to_string()),
            search_source: Some(SearchSource::Steam),
            ..Default::default()
        },
        SearchQuery {
            status: Some(WorkshopItemStatus::Removed),
            search_source: Some(SearchSource::Steam),
            ..Default::default()
        },
    ] {
        let err = svc
            .search(&bad_query, None)
            .await
            .expect_err("explicit steam must reject local-only filter/sort");
        assert!(matches!(
            err.downcast_ref::<SearchServiceError>(),
            Some(SearchServiceError::UnsupportedForSource(_))
        ));
    }

    // 4. Omitted source (default = steam) routes title sort cleanly to catalog.
    let title_default = svc
        .search(
            &SearchQuery {
                sort: Some("title".to_string()),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(title_default.mode, SearchExecutionMode::Catalog);
    assert_eq!(title_default.response.total, 1);

    // 5. Explicit source = catalog rejects Steam-only sorts (trend, toprated).
    for steam_sort in ["trend", "toprated"] {
        let err = svc
            .search(
                &SearchQuery {
                    sort: Some(steam_sort.to_string()),
                    search_source: Some(SearchSource::Catalog),
                    ..Default::default()
                },
                None,
            )
            .await
            .expect_err("catalog must reject steam-only sort");
        assert!(matches!(
            err.downcast_ref::<SearchServiceError>(),
            Some(SearchServiceError::UnsupportedForSource(_))
        ));
    }
}

#[tokio::test]
async fn direct_exact_and_bare_id_enforce_strict_steam_tombstone_ttl_and_sort_rules() {
    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let upstream = Arc::new(crate::upstream::MockWorkshopUpstream::new());
    let config_store = Arc::new(CatalogConfigStore::new(
        None,
        crate::config::CatalogConfig::default(),
    ));
    let svc = Arc::new(CatalogSearchService::new(
        config_store.clone(),
        repo.clone(),
        upstream.clone(),
    ));

    // 1. Tombstoned indexed item: stays suppressed while fresh, recovers from Steam once item_ttl_secs expires.
    let mut tombstoned = unit_sample_item(910001, "Restored Campaign");
    tombstoned.status = WorkshopItemStatus::Removed;
    repo.upsert_item(&tombstoned, false, true).unwrap();
    let mut restored = unit_sample_item(910001, "Restored Campaign Live");
    restored.time_updated = Some(1_800_000_000);
    upstream.insert_item(restored.clone());

    let fresh_res = svc
        .search(
            &SearchQuery {
                query: Some("#910001".to_string()),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(fresh_res.response.total, 0);
    assert_eq!(upstream.fetch_count(WorkshopId(910001)), 0);

    // Age the tombstone past item_ttl_secs so Steam re-verification runs.
    repo.with_transaction(|tx| {
        tx.execute(
            "UPDATE workshop_items
             SET last_verified_at = '2020-01-01T00:00:00Z',
                 visibility_verified_at = '2020-01-01T00:00:00Z'
             WHERE workshop_id = 910001",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    let restored_res = svc
        .search(
            &SearchQuery {
                query: Some("#910001".to_string()),
                search_source: Some(SearchSource::Steam),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(restored_res.mode, SearchExecutionMode::Steam);
    assert_eq!(restored_res.response.total, 1);
    assert_eq!(
        restored_res.response.items[0].title,
        "Restored Campaign Live"
    );
    assert_eq!(upstream.fetch_count(WorkshopId(910001)), 1);

    // 2. Explicit source=steam does not silently serve unverified stale local catalog rows.
    let stale_local = unit_sample_item(910002, "Stale Local Title");
    repo.upsert_item(&stale_local, false, true).unwrap();
    let fresh_steam = unit_sample_item(910002, "Fresh Steam Title");
    upstream.insert_item(fresh_steam);

    let strict_live = svc
        .search(
            &SearchQuery {
                query: Some("#910002".to_string()),
                sort: Some("title".to_string()),
                search_source: Some(SearchSource::Steam),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(strict_live.mode, SearchExecutionMode::Steam);
    assert_eq!(strict_live.response.total, 1);
    assert_eq!(strict_live.response.items[0].title, "Fresh Steam Title");
    assert_eq!(upstream.fetch_count(WorkshopId(910002)), 1);

    // Direct #ID still rejects non-active status under explicit source=steam.
    let bad_status = svc
        .search(
            &SearchQuery {
                query: Some("#910002".to_string()),
                status: Some(WorkshopItemStatus::Removed),
                search_source: Some(SearchSource::Steam),
                ..Default::default()
            },
            None,
        )
        .await
        .expect_err("explicit steam direct query must reject non-active status");
    assert!(matches!(
        bad_status.downcast_ref::<SearchServiceError>(),
        Some(SearchServiceError::UnsupportedForSource(_))
    ));

    // 3. Bare 6+ digit ID under explicit source=steam surfaces SteamUnavailable if GetDetails fails
    //    and QueryFiles does not contain the ID.
    upstream.set_fail_fetches(true);
    let bare_err = svc
        .search(
            &SearchQuery {
                query: Some("910003".to_string()),
                search_source: Some(SearchSource::Steam),
                ..Default::default()
            },
            None,
        )
        .await
        .expect_err("bare 6-digit ID should surface SteamUnavailable on explicit steam");
    assert!(matches!(
        bare_err.downcast_ref::<SearchServiceError>(),
        Some(SearchServiceError::SteamUnavailable(_))
    ));
    upstream.set_fail_fetches(false);

    // 4. sync.enable_read_through = false + explicit source=steam returns SteamUnavailable
    //    instead of serving SQLite labeled as steam.
    config_store
        .update(|cfg| cfg.sync.enable_read_through = false)
        .unwrap();
    let rt_disabled_err = svc
        .search(
            &SearchQuery {
                query: Some("#910002".to_string()),
                search_source: Some(SearchSource::Steam),
                ..Default::default()
            },
            None,
        )
        .await
        .expect_err("disabled read-through must return SteamUnavailable for explicit steam");
    assert!(matches!(
        rt_disabled_err.downcast_ref::<SearchServiceError>(),
        Some(SearchServiceError::SteamUnavailable(_))
    ));
}
