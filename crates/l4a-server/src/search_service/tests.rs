use super::steam_fetch::{CachedSteamPage, SharedSteamPage, MAX_SEARCH_CACHE_ENTRIES};
use super::types::SteamFetchCtx;
use super::*;
use crate::config::CatalogConfig;
use crate::db::{CatalogIndexPolicy, QueryAbortedError, MAX_NEGATIVE_CACHE_ENTRIES};
use crate::upstream::{
    MockWorkshopUpstream, SteamSearchRequest, SteamSearchTarget, WorkshopObservation,
    WorkshopQueryPage, MATCHING_FILE_TYPE_ITEMS, QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
    QUERY_TYPE_RANKED_BY_PUBLICATION_DATE, QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
    QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS, QUERY_TYPE_RANKED_BY_TREND,
    QUERY_TYPE_RANKED_BY_VOTE,
};
use crate::{build_router, ServerState};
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

async fn assert_status(app: &axum::Router, uri: &str, bearer: Option<&str>, expected: StatusCode) {
    assert_eq!(
        oneshot_get(app, uri, bearer).await.status(),
        expected,
        "{uri}"
    );
}

async fn oneshot_json<T: DeserializeOwned>(app: &axum::Router, uri: &str) -> (StatusCode, T) {
    let resp = oneshot_get(app, uri, None).await;
    let status = resp.status();
    let body = to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

fn unit_item(id: u64, title: &str) -> WorkshopItemRecord {
    WorkshopItemRecord {
        description: Some(format!("Description for {title}")),
        file_url: Some(format!("https://cdn.steamusercontent.com/ugc/{id}.vpk")),
        file_size: Some(1024),
        tags: vec!["Campaigns".to_string()],
        favorites: Some(10),
        ..crate::test_sample_item(id, WorkshopItemStatus::Active, title)
    }
}

fn mk_svc(
    repo: Arc<ServerRepo>,
    cfg: CatalogConfig,
) -> (
    Arc<CatalogSearchService>,
    Arc<MockWorkshopUpstream>,
    Arc<CatalogConfigStore>,
) {
    let config_store = Arc::new(CatalogConfigStore::new(None, cfg));
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let svc = Arc::new(CatalogSearchService::new(
        config_store.clone(),
        repo,
        upstream.clone(),
    ));
    (svc, upstream, config_store)
}

fn sq(q: &str) -> SearchQuery {
    SearchQuery {
        query: Some(q.into()),
        ..Default::default()
    }
}

fn sq_src(q: &str, src: SearchSource) -> SearchQuery {
    SearchQuery {
        query: Some(q.into()),
        search_source: Some(src),
        ..Default::default()
    }
}

fn text_req(kw: &str) -> SteamSearchRequest {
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
    }
}

fn insert_text_hit(upstream: &MockWorkshopUpstream, kw: &str, item: WorkshopItemRecord) {
    upstream.insert_search_page(
        text_req(kw),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopFetchOutcome::Found { item }.into()],
        },
    );
}

fn hold_writer(
    repo: &Arc<ServerRepo>,
) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let r = Arc::clone(repo);
    let handle = std::thread::spawn(move || {
        r.with_transaction(|_| {
            let _ = locked_tx.send(());
            let _ = release_rx.recv();
            Ok(())
        })
        .unwrap();
    });
    locked_rx.recv().unwrap();
    (release_tx, handle)
}

async fn wait_until(mut cond: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while !cond() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

async fn search_service_err(
    svc: &Arc<CatalogSearchService>,
    query: &SearchQuery,
) -> SearchServiceError {
    svc.search(query, None)
        .await
        .unwrap_err()
        .downcast_ref::<SearchServiceError>()
        .cloned()
        .expect("expected SearchServiceError")
}

#[test]
fn resolves_steam_language_from_query_accept_header_and_default() {
    for (tag, expected) in [
        ("en", Some(0)),
        ("en-US", Some(0)),
        ("en-HK", Some(0)),
        ("en-TW", Some(0)),
        ("pt-MO", Some(11)),
        ("zh", Some(6)),
        ("zh-CN", Some(6)),
        ("zh-Hans-HK", Some(6)),
        ("schinese", Some(6)),
        ("zh-TW", Some(7)),
        ("zh-Hant", Some(7)),
        ("zh-Hant-US", Some(7)),
        ("zh_HK", Some(7)),
        ("tchinese", Some(7)),
        ("ja", Some(10)),
        ("ko", Some(4)),
        ("ru", Some(8)),
        ("pt-BR", Some(22)),
        ("es-419", Some(27)),
        ("uk", Some(26)),
        ("ukrainian", Some(26)),
    ] {
        assert_eq!(parse_steam_language_tag(tag), expected, "{tag}");
    }
    for (q, accept, def, expected) in [
        (Some("uk-UA"), None, "english", 26),
        (None, Some("uk-UA,en;q=0.8"), "english", 26),
        (Some("zh-CN"), Some("en-US,en;q=0.9"), "english", 6),
        (
            None,
            Some("en-US;q=0.5, zh-TW;q=0.9, ja;q=0.8"),
            "english",
            7,
        ),
        (None, Some("xx-INVALID"), "schinese", 6),
        (None, None, "unknown", 0),
    ] {
        assert_eq!(resolve_steam_language(q, accept, def), expected);
    }
}

#[test]
fn maps_search_targets_and_sort_plans() {
    for (raw, expected) in [
        (None, None),
        (Some("all"), None),
        (Some("title"), Some(SteamSearchTarget::Title)),
        (Some("1"), Some(SteamSearchTarget::Title)),
        (Some("description"), Some(SteamSearchTarget::Description)),
        (Some("2"), Some(SteamSearchTarget::Description)),
    ] {
        assert_eq!(SearchTarget::parse_lenient(raw).to_steam(), expected);
    }
    for (sort, has_text, qt, days) in [
        (None, true, QUERY_TYPE_RANKED_BY_TEXT_SEARCH, None),
        (
            None,
            false,
            QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
            None,
        ),
        (Some("trend"), true, QUERY_TYPE_RANKED_BY_TREND, Some(7)),
        (Some("toprated"), false, QUERY_TYPE_RANKED_BY_VOTE, None),
        (
            Some("updated"),
            true,
            QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
            None,
        ),
        (
            Some("newest"),
            false,
            QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
            None,
        ),
    ] {
        let plan = SearchSort::parse_lenient(sort).steam_plan(has_text);
        assert_eq!((plan.query_type, plan.days), (qt, days));
    }
}

#[tokio::test]
async fn search_warming_waits_for_a_reader_without_reserving_the_writer() {
    use std::future::{poll_fn, Future};
    use std::task::Poll;

    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let reader = repo.read_gate().acquire().await.unwrap();
    let item = unit_item(7_900, "Warm cache test");
    let wid = item.workshop_id;
    let mut warming = Box::pin(repo.warm_search_results(
        vec![WorkshopFetchOutcome::Found { item }.into()],
        CatalogIndexPolicy::RefreshUnindexedCache,
        repo.search_restriction_generation(),
    ));
    assert!(poll_fn(|cx| Poll::Ready(warming.as_mut().poll(cx).is_pending())).await);

    tokio::time::timeout(
        Duration::from_secs(2),
        repo.write_async(|r| r.set_sync_state("test_write", "complete")),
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
    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let (svc, upstream, _) = mk_svc(repo.clone(), CatalogConfig::default());
    insert_text_hit(&upstream, "WarmOnce", unit_item(7901, "WarmOnce Map"));
    let query = SearchQuery {
        language: Some("en".to_string()),
        ..sq("WarmOnce")
    };

    let first = svc.search(&query, None).await.unwrap();
    assert_eq!(
        (first.mode, first.response.total),
        (SearchExecutionMode::Steam, 1)
    );

    wait_until(|| repo.get_item(WorkshopId(7901)).unwrap().is_some()).await;

    repo.with_transaction(|tx| {
        Ok(tx
            .execute("DELETE FROM workshop_items WHERE workshop_id = 7901", [])
            .map(|_| ())?)
    })
    .unwrap();
    assert_eq!(svc.search(&query, None).await.unwrap().response.total, 1);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(repo.get_item(WorkshopId(7901)).unwrap().is_none());
    assert_eq!(upstream.recorded_searches().len(), 1);
}

#[test]
fn insert_only_cache_skips_existing_rows_atomically() {
    let repo = ServerRepo::open_in_memory().unwrap();
    let mut canonical = unit_item(7902, "English Canonical");
    canonical.description = Some("Full English Description".to_string());
    repo.upsert_item(&canonical, false, true).unwrap();

    let mut localized = unit_item(7902, "中文译名");
    localized.fetched_at = Utc::now() + chrono::Duration::seconds(60);
    let fresh = unit_item(7903, "新入库条目");

    repo.apply_upstream_outcomes_with_policy(
        &[
            WorkshopFetchOutcome::Found { item: localized }.into(),
            WorkshopFetchOutcome::Found { item: fresh }.into(),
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
    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let mut cfg = CatalogConfig::default();
    cfg.search.cache_steam_results = false;
    let (svc, upstream, _) = mk_svc(repo.clone(), cfg);

    let now = Utc::now();
    let mut item = unit_item(80000, "Once visible item");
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
    let query = sq("Once visible");
    let request = text_req("Once visible");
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
    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let mut cfg = CatalogConfig::default();
    cfg.steam.request_concurrency = 1;
    cfg.search.cache_ttl_secs = 0;
    let (svc, mock, _) = mk_svc(repo, cfg);
    for (idx, kw) in ["HoldSlot", "DropWhileQueued", "StillWaiting"]
        .into_iter()
        .enumerate()
    {
        insert_text_hit(&mock, kw, unit_item(8200 + idx as u64, kw));
    }

    let (hold_entered, hold_release) = mock.gate_search_keyword("HoldSlot");
    let make_query = |kw: &str| SearchQuery {
        language: Some("en".to_string()),
        ..sq(kw)
    };

    let (s1, q1) = (Arc::clone(&svc), make_query("HoldSlot"));
    let hold_task = tokio::spawn(async move { s1.search(&q1, None).await.unwrap() });
    hold_entered.notified().await;

    let (s2, q2) = (Arc::clone(&svc), make_query("DropWhileQueued"));
    let drop_task = tokio::spawn(async move { s2.search(&q2, None).await });

    let (s3, q3) = (Arc::clone(&svc), make_query("StillWaiting"));
    let wait_task = tokio::spawn(async move { s3.search(&q3, None).await.unwrap() });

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
    assert_eq!(hold_task.await.unwrap().mode, SearchExecutionMode::Steam);
    assert_eq!(wait_task.await.unwrap().mode, SearchExecutionMode::Steam);

    tokio::time::timeout(Duration::from_secs(2), async {
        while !svc.inflight_pages.is_empty().await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();

    let keywords: Vec<_> = mock
        .recorded_searches()
        .into_iter()
        .map(|r| r.search_text)
        .collect();
    assert!(keywords.contains(&Some("HoldSlot".to_string())));
    assert!(keywords.contains(&Some("StillWaiting".to_string())));
    assert!(
        !keywords.contains(&Some("DropWhileQueued".to_string())),
        "abandoned search sent RPC: {keywords:?}"
    );
}

#[tokio::test]
async fn local_search_bulkhead_sheds_overload_fast_while_steam_stays_independent() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
    repo.upsert_item(&unit_item(8301, "Saturated Local"), false, true)
        .unwrap();

    let test_password = crate::auth::generate_token();
    let mut cfg = CatalogConfig::default();
    cfg.admin.password = test_password.clone();
    let (base_svc, upstream, config_store) = mk_svc(repo.clone(), cfg);
    insert_text_hit(
        &upstream,
        "SteamSurvives",
        unit_item(8302, "SteamSurvives Map"),
    );

    let mut svc = CatalogSearchService::new(config_store.clone(), repo.clone(), upstream.clone());
    svc.local_search_queue_wait = Duration::from_millis(50);
    svc.local_search_timeout = Duration::from_millis(200);
    let svc = Arc::new(svc);
    drop(base_svc);

    let held: Vec<_> = (0..svc.local_search_gate.available_permits())
        .map(|_| svc.local_search_gate.try_acquire().unwrap())
        .collect();

    let started = Instant::now();
    let err = svc
        .search(
            &SearchQuery {
                sort: Some("title".into()),
                ..sq("Saturated")
            },
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(
        err.downcast_ref::<QueryAbortedError>(),
        Some(&QueryAbortedError::Busy)
    );
    assert!(started.elapsed() < Duration::from_millis(1500));

    let steam = svc
        .search(
            &SearchQuery {
                language: Some("en".into()),
                ..sq("SteamSurvives")
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        (
            steam.mode,
            steam.response.total,
            steam.response.items[0].workshop_id
        ),
        (SearchExecutionMode::Steam, 1, WorkshopId(8302))
    );

    let mut state =
        ServerState::with_components(config_store.clone(), repo.clone(), upstream.clone());
    let admin_token = state.auth.login("admin", &test_password).unwrap().token;
    state.search = Arc::clone(&svc);
    let app = build_router(state);

    assert_status(
        &app,
        "/api/v1/items/search?q=Saturated&source=catalog",
        None,
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    assert_status(
        &app,
        "/api/v1/admin/items/search?q=Saturated",
        Some(&admin_token),
        StatusCode::OK,
    )
    .await;

    let (admin_entered_tx, admin_entered_rx) = tokio::sync::oneshot::channel();
    let (admin_release_tx, admin_release_rx) = tokio::sync::oneshot::channel();
    let repo_admin = Arc::clone(&repo);
    let held_admin = tokio::spawn(async move {
        repo_admin
            .read_admin_async(move |_| {
                let _ = admin_entered_tx.send(());
                let _ = admin_release_rx.blocking_recv();
                Ok(())
            })
            .await
    });
    admin_entered_rx.await.unwrap();
    assert_status(
        &app,
        "/api/v1/admin/items/search?q=Saturated",
        Some(&admin_token),
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    let _ = admin_release_tx.send(());
    held_admin.await.unwrap().unwrap();

    assert_status(&app, "/api/v1/health", None, StatusCode::OK).await;
    assert_status(&app, "/api/v1/items/8301", None, StatusCode::OK).await;
    drop(held);

    let timeout_repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let (lock_release_tx, blocker) = hold_writer(&timeout_repo);
    let mut timeout_svc =
        CatalogSearchService::new(config_store.clone(), timeout_repo.clone(), upstream.clone());
    timeout_svc.local_search_timeout = Duration::from_millis(30);
    let mut timeout_state = ServerState::with_components(config_store, timeout_repo, upstream);
    timeout_state.search = Arc::new(timeout_svc);
    let timeout_app = build_router(timeout_state);
    assert_status(
        &timeout_app,
        "/api/v1/items/search?q=Saturated&source=catalog",
        None,
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;

    let _ = lock_release_tx.send(());
    blocker.join().unwrap();
}

#[tokio::test]
async fn visibility_write_gate_bounds_pending_sqlite_writes_and_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
    repo.upsert_item(&unit_item(8401, "ShouldNotLeakWhenUnverified"), false, true)
        .unwrap();

    let (base_svc, upstream, config_store) = mk_svc(repo.clone(), CatalogConfig::default());
    drop(base_svc);
    for idx in 0..8u32 {
        let mut unlisted = unit_item(8401, "ShouldNotLeakWhenUnverified");
        unlisted.time_updated = Some(1_700_000_500 + i64::from(idx));
        upstream.insert_search_page(
            text_req(&format!("ShouldNotLeak_{idx}")),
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
    let mut state = ServerState::with_components(config_store, repo.clone(), upstream);
    state.search = Arc::clone(&svc);
    let app = build_router(state);

    let (release_tx, writer_holder) = hold_writer(&repo);
    let tasks: Vec<_> = (0..8u32)
        .map(|idx| {
            let app_clone = app.clone();
            tokio::spawn(async move {
                oneshot_get(
                    &app_clone,
                    &format!("/api/v1/items/search?q=ShouldNotLeak_{idx}"),
                    None,
                )
                .await
            })
        })
        .collect();

    let read_started = Instant::now();
    assert_status(&app, "/api/v1/health", None, StatusCode::OK).await;
    assert_status(&app, "/api/v1/items/8401", None, StatusCode::OK).await;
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

    wait_until(|| {
        svc.visibility_write_gate.available_permits() >= MAX_CONCURRENT_VISIBILITY_WRITES
    })
    .await;
    assert_eq!(
        repo.get_item(WorkshopId(8401)).unwrap().unwrap().is_listed,
        Some(false)
    );
    assert_status(
        &app,
        "/api/v1/items/search?q=ShouldNotLeak_0",
        None,
        StatusCode::OK,
    )
    .await;
}

#[tokio::test]
async fn hash_prefixed_id_and_schemeless_steam_url_resolve_untyped_exact_collections() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
    let mut short_collection = unit_item(42, "Short ID Coop Collection");
    short_collection.file_type = WorkshopFileType::Collection;
    repo.upsert_item(&short_collection, false, true).unwrap();

    let mut cfg = CatalogConfig::default();
    cfg.search.default_source = SearchSource::Catalog;
    let app = build_router(ServerState::with_components(
        Arc::new(CatalogConfigStore::new(None, cfg)),
        repo,
        Arc::new(MockWorkshopUpstream::new()),
    ));

    for uri in [
        "/api/v1/items/search?q=%2342",
        "/api/v1/items/search?q=steamcommunity.com/sharedfiles/filedetails/?id=42",
    ] {
        let (status, parsed): (_, SearchResponse) = oneshot_json(&app, uri).await;
        assert_eq!(
            (
                status,
                parsed.total,
                parsed.items[0].workshop_id,
                parsed.items[0].file_type
            ),
            (
                StatusCode::OK,
                1,
                WorkshopId(42),
                WorkshopFileType::Collection
            ),
            "{uri}"
        );
    }

    let (status, filtered): (_, SearchResponse) =
        oneshot_json(&app, "/api/v1/items/search?q=%2342&fileType=item").await;
    assert_eq!((status, filtered.total), (StatusCode::OK, 0));
    assert_status(&app, "/api/v1/items/search?q=%230", None, StatusCode::OK).await;
}

#[tokio::test]
async fn moka_page_cache_bounds_capacity_expires_stale_and_guards_invalidation() {
    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let (svc, _, _) = mk_svc(repo.clone(), CatalogConfig::default());
    let gen0 = repo.search_restriction_generation();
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
            text_req(&format!("cap_{idx}")),
            CachedSteamPage {
                page: make_page(idx, gen0),
                cached_at: Instant::now(),
            },
        );
    }
    svc.page_cache.run_pending_tasks();
    assert!(svc.page_cache.entry_count() <= MAX_SEARCH_CACHE_ENTRIES);

    let stale_req = text_req("stale");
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

    let ptr_req = text_req("ptr_guard");
    let (old_page, new_page) = (make_page(10, gen0), make_page(20, gen0));
    svc.page_cache.insert(
        ptr_req.clone(),
        CachedSteamPage {
            page: Arc::clone(&new_page),
            cached_at: Instant::now(),
        },
    );
    svc.invalidate_cached_page_if_same(&ptr_req, &old_page);
    assert!(Arc::ptr_eq(
        &svc.lookup_cached_page(&ptr_req, make_ctx(Duration::from_secs(60)))
            .unwrap(),
        &new_page
    ));
    svc.invalidate_cached_page_if_same(&ptr_req, &new_page);
    assert!(!svc.page_cache.contains_key(&ptr_req));
}

#[tokio::test]
async fn explicit_steam_is_strict_while_default_steam_falls_back_to_catalog() {
    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    repo.upsert_item(&unit_item(8501, "Fallback Map"), false, true)
        .unwrap();
    let (svc, upstream, _) = mk_svc(repo, CatalogConfig::default());
    upstream.set_fail_searches(true);

    let default_fallback = svc.search(&sq("Fallback"), None).await.unwrap();
    assert_eq!(
        (
            default_fallback.mode,
            default_fallback.response.items.len(),
            default_fallback.response.items[0].workshop_id
        ),
        (SearchExecutionMode::CatalogFallback, 1, WorkshopId(8501))
    );

    assert!(matches!(
        search_service_err(&svc, &sq_src("Fallback", SearchSource::Steam)).await,
        SearchServiceError::SteamUnavailable(_)
    ));

    for bad_query in [
        SearchQuery {
            sort: Some("title".into()),
            search_source: Some(SearchSource::Steam),
            ..Default::default()
        },
        SearchQuery {
            sort: Some("updated_asc".into()),
            search_source: Some(SearchSource::Steam),
            ..Default::default()
        },
        SearchQuery {
            status: Some(WorkshopItemStatus::Removed),
            search_source: Some(SearchSource::Steam),
            ..Default::default()
        },
        SearchQuery {
            sort: Some("trend".into()),
            search_source: Some(SearchSource::Catalog),
            ..Default::default()
        },
        SearchQuery {
            sort: Some("toprated".into()),
            search_source: Some(SearchSource::Catalog),
            ..Default::default()
        },
    ] {
        assert!(matches!(
            search_service_err(&svc, &bad_query).await,
            SearchServiceError::UnsupportedForSource(_)
        ));
    }

    let title_default = svc
        .search(
            &SearchQuery {
                sort: Some("title".into()),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        (title_default.mode, title_default.response.total),
        (SearchExecutionMode::Catalog, 1)
    );
}

#[tokio::test]
async fn direct_exact_and_bare_id_enforce_strict_steam_tombstone_ttl_and_sort_rules() {
    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let (svc, upstream, config_store) = mk_svc(repo.clone(), CatalogConfig::default());

    let mut tombstoned = unit_item(910001, "Restored Campaign");
    tombstoned.status = WorkshopItemStatus::Removed;
    repo.upsert_item(&tombstoned, false, true).unwrap();
    let mut restored = unit_item(910001, "Restored Campaign Live");
    restored.time_updated = Some(1_800_000_000);
    upstream.insert_item(restored);

    assert_eq!(
        svc.search(&sq("#910001"), None)
            .await
            .unwrap()
            .response
            .total,
        0
    );
    assert_eq!(upstream.fetch_count(WorkshopId(910001)), 0);

    repo.with_transaction(|tx| {
        tx.execute("UPDATE workshop_items SET last_verified_at = '2020-01-01T00:00:00Z', visibility_verified_at = '2020-01-01T00:00:00Z' WHERE workshop_id = 910001", [])?;
        Ok(())
    })
    .unwrap();

    let restored_res = svc
        .search(&sq_src("#910001", SearchSource::Steam), None)
        .await
        .unwrap();
    assert_eq!(
        (
            restored_res.mode,
            restored_res.response.total,
            restored_res.response.items[0].title.as_str()
        ),
        (SearchExecutionMode::Steam, 1, "Restored Campaign Live")
    );
    assert_eq!(upstream.fetch_count(WorkshopId(910001)), 1);

    repo.upsert_item(&unit_item(910002, "Stale Local Title"), false, true)
        .unwrap();
    upstream.insert_item(unit_item(910002, "Fresh Steam Title"));

    let strict_live = svc
        .search(
            &SearchQuery {
                sort: Some("title".into()),
                ..sq_src("#910002", SearchSource::Steam)
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        (
            strict_live.mode,
            strict_live.response.total,
            strict_live.response.items[0].title.as_str()
        ),
        (SearchExecutionMode::Steam, 1, "Fresh Steam Title")
    );
    assert_eq!(upstream.fetch_count(WorkshopId(910002)), 1);

    assert!(matches!(
        search_service_err(
            &svc,
            &SearchQuery {
                status: Some(WorkshopItemStatus::Removed),
                ..sq_src("#910002", SearchSource::Steam)
            }
        )
        .await,
        SearchServiceError::UnsupportedForSource(_)
    ));

    upstream.set_fail_fetches(true);
    assert!(matches!(
        search_service_err(&svc, &sq_src("910003", SearchSource::Steam)).await,
        SearchServiceError::SteamUnavailable(_)
    ));
    upstream.set_fail_fetches(false);

    config_store
        .update(|cfg| cfg.sync.enable_read_through = false)
        .unwrap();
    assert!(matches!(
        search_service_err(&svc, &sq_src("#910002", SearchSource::Steam)).await,
        SearchServiceError::SteamUnavailable(_)
    ));
}
