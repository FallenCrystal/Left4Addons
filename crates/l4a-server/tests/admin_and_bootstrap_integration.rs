mod common;

use axum::http::{header, StatusCode};
use common::{json_request, raw_request, sample_item};
use l4a_protocol::{
    AdminLoginResponse, AdminSessionInfo, CatalogOverviewResponse, CatalogSyncStatus,
    SearchResponse, SteamAuthFlowState, SteamAuthFlowStatus, SteamAuthMode, WorkshopFetchOutcome,
    WorkshopId,
};
use l4a_server::{
    build_router,
    config::{CatalogConfig, CatalogConfigStore},
    db::ServerRepo,
    upstream::{
        MockWorkshopUpstream, WorkshopQueryPage, MATCHING_FILE_TYPE_ITEMS,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE, QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
    },
    ServerState,
};
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn admin_session_toml_config_incremental_backfill_and_steam_auth_flows_work() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("catalog.toml");
    let db_path = dir.path().join("catalog.db");

    // 1. First run auto-generates catalog.toml with strong random admin password
    let (mut cfg, created) = CatalogConfig::load_or_init(&config_path).unwrap();
    assert!(created);
    assert!(config_path.is_file());
    assert!(cfg.admin.password.starts_with("cat_"));
    cfg.server.db_path = db_path;
    cfg.save_to(&config_path).unwrap();

    let (reloaded, created_again) = CatalogConfig::load_or_init(&config_path).unwrap();
    assert!(!created_again);
    let initial_password = reloaded.admin.password.clone();

    let upstream = Arc::new(MockWorkshopUpstream::new());
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 2,
            next_cursor: None,
            outcomes: vec![
                WorkshopFetchOutcome::Found {
                    item: sample_item(
                        7001,
                        "Updated Map A",
                        5500,
                        Some("https://cdn.steamusercontent.com/ugc/7001.vpk"),
                    ),
                }
                .into(),
                WorkshopFetchOutcome::Found {
                    item: sample_item(
                        7002,
                        "Updated Map B",
                        5400,
                        Some("https://cdn.steamusercontent.com/ugc/7002.vpk"),
                    ),
                }
                .into(),
            ],
        },
    );
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 2,
            next_cursor: Some("cursor_page_2".into()),
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: sample_item(
                    7003,
                    "Backfill Item",
                    4000,
                    Some("https://cdn.steamusercontent.com/ugc/7003.vpk"),
                ),
            }
            .into()],
        },
    );

    let store = Arc::new(CatalogConfigStore::new(Some(config_path.clone()), reloaded));
    let repo = Arc::new(ServerRepo::open(&store.get().server.db_path).unwrap());
    let state = ServerState::with_components(store.clone(), repo, upstream);
    let app = build_router(state.clone());

    // 2. Admin UI HTML and empty-password 503 security check
    let (status, _, html) = raw_request(&app, "GET", "/admin/", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&html).contains("Left4Addons Catalog Console"));

    let empty_app = build_router(ServerState::in_memory("").unwrap());
    let (status, _) = json_request(&empty_app, "GET", "/api/v1/admin/stats", vec![], None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);

    // 3. Login via /api/v1/admin/auth/login sets HttpOnly cookie and authenticates subsequent Cookie requests
    let (status, login_headers, login_bytes) = raw_request(
        &app,
        "POST",
        "/api/v1/admin/auth/login",
        vec![],
        Some(json!({ "username": "admin", "password": initial_password })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let login_resp: AdminLoginResponse = serde_json::from_slice(&login_bytes).unwrap();
    let set_cookie = login_headers
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("; Secure"));
    let cookie_pair = set_cookie.split(';').next().unwrap();

    let (status, me_bytes) = json_request(
        &app,
        "GET",
        "/api/v1/admin/auth/me",
        vec![("Cookie", cookie_pair)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let me: AdminSessionInfo = serde_json::from_slice(&me_bytes).unwrap();
    assert!(me.authenticated);
    assert_eq!(me.username.as_deref(), Some("admin"));

    let csrf_token = me.csrf_token.as_deref().unwrap();
    let cookie_write = vec![("Cookie", cookie_pair), ("X-L4A-CSRF", csrf_token)];
    for headers in [
        vec![("Cookie", cookie_pair)],
        vec![("Cookie", cookie_pair), ("X-L4A-CSRF", "wrong-token")],
    ] {
        let (status, _) =
            json_request(&app, "POST", "/api/v1/admin/sync/trigger", headers, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    // 4. Update sync config & trigger incremental + backfill sync
    let bearer = format!("Bearer {}", login_resp.token);
    let mut sync_patch = json!({
        "enableReadThrough": true,
        "itemTtlSecs": 600,
        "listingRecheckTtlSecs": 3600,
        "enableIncrementalSync": true,
        "incrementalIntervalSecs": 120,
        "incrementalPagesPerTick": 2,
        "enableBackfill": true,
        "backfillIntervalSecs": 10,
        "backfillBatchSize": 25
    });
    let (status, bytes) = json_request(
        &app,
        "PATCH",
        "/api/v1/admin/config/sync",
        vec![("Authorization", &bearer)],
        Some(sync_patch.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let updated: CatalogSyncStatus = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(updated.config.listing_recheck_ttl_secs, 3_600);

    sync_patch
        .as_object_mut()
        .unwrap()
        .remove("listingRecheckTtlSecs");
    sync_patch["incrementalIntervalSecs"] = json!(150);
    let (status, bytes) = json_request(
        &app,
        "PATCH",
        "/api/v1/admin/config/sync",
        vec![("Authorization", &bearer)],
        Some(sync_patch),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let updated: CatalogSyncStatus = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(updated.config.incremental_interval_secs, 150);
    assert_eq!(updated.config.listing_recheck_ttl_secs, 3_600);

    let (status, sync_bytes) = json_request(
        &app,
        "POST",
        "/api/v1/admin/sync/trigger",
        cookie_write.clone(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let sync_status: CatalogSyncStatus = serde_json::from_slice(&sync_bytes).unwrap();
    assert_eq!(sync_status.last_incremental_upserted, 2);
    assert_eq!(sync_status.high_water_time_updated, Some(5500));

    let bf_count = state.sync.run_backfill_step_once().await.unwrap();
    assert_eq!(bf_count, 1);

    let (status, ov_bytes) = json_request(
        &app,
        "GET",
        "/api/v1/admin/overview",
        vec![("Cookie", cookie_pair)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let overview: CatalogOverviewResponse = serde_json::from_slice(&ov_bytes).unwrap();
    assert_eq!(overview.stats.total_items, 3);
    assert_eq!(
        overview.sync.backfill_cursor.as_deref(),
        Some("cursor_page_2")
    );
    assert_eq!(overview.sync.backfill_synced_total, 1);

    // 5. SteamKit CM QR & Credentials + Guard auth flows
    let (status, qr_bytes) = json_request(
        &app,
        "POST",
        "/api/v1/admin/steam/auth/qr/start",
        cookie_write.clone(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let qr_flow: SteamAuthFlowStatus = serde_json::from_slice(&qr_bytes).unwrap();
    assert_eq!(qr_flow.state, SteamAuthFlowState::WaitingForScan);
    assert!(qr_flow.qr_svg.as_deref().unwrap().contains("<svg"));

    let (status, cred_bytes) = json_request(
        &app,
        "POST",
        "/api/v1/admin/steam/auth/credentials",
        cookie_write.clone(),
        Some(json!({ "accountName": "valve_bot", "password": "secret" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let cred_flow: SteamAuthFlowStatus = serde_json::from_slice(&cred_bytes).unwrap();
    assert_eq!(cred_flow.state, SteamAuthFlowState::WaitingForCode);

    let (status, guard_bytes) = json_request(
        &app,
        "POST",
        "/api/v1/admin/steam/auth/guard",
        cookie_write.clone(),
        Some(json!({ "flowId": cred_flow.flow_id, "code": "A1B2C" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let guard_done: SteamAuthFlowStatus = serde_json::from_slice(&guard_bytes).unwrap();
    assert_eq!(guard_done.state, SteamAuthFlowState::Succeeded);
    assert_eq!(state.upstream.status().await.mode, SteamAuthMode::Account);

    // 6. Change admin password and verify persistence in catalog.toml on disk
    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/admin/auth/password",
        cookie_write.clone(),
        Some(json!({
            "currentPassword": initial_password,
            "newPassword": "updated-super-strong-pass"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (disk_cfg, _) = CatalogConfig::load_or_init(&config_path).unwrap();
    assert_eq!(disk_cfg.admin.password, "updated-super-strong-pass");
    assert_eq!(disk_cfg.sync.item_ttl_secs, 600);
    assert_eq!(disk_cfg.sync.listing_recheck_ttl_secs, 3_600);
    assert!(disk_cfg.sync.enable_backfill);

    // Batch > 200 rejected with 400 Bad Request
    let too_many: Vec<String> = (1..=201).map(|i| i.to_string()).collect();
    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(json!({ "ids": too_many })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn config_write_failure_preserves_password_settings_and_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.toml");
    std::fs::create_dir(&path).unwrap();
    let old_password = l4a_server::auth::generate_token();
    let new_password = l4a_server::auth::generate_token();
    let mut config = CatalogConfig::default();
    config.admin.password = old_password.clone();
    let store = Arc::new(CatalogConfigStore::new(Some(path.clone()), config));
    let state = ServerState::with_components(
        store.clone(),
        Arc::new(ServerRepo::open_in_memory().unwrap()),
        Arc::new(MockWorkshopUpstream::new()),
    );
    let app = build_router(state.clone());

    let old_interval = store.get().sync.incremental_interval_secs;
    assert!(store
        .update(|cfg| cfg.sync.incremental_interval_secs = 321)
        .is_err());
    assert_eq!(store.get().sync.incremental_interval_secs, old_interval);
    let other_session = state.auth.login("admin", &old_password).unwrap();
    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/admin/auth/password",
        vec![("X-Admin-Token", &old_password)],
        Some(json!({"currentPassword": old_password, "newPassword": new_password})),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(store.get().admin.password, old_password);
    assert!(state.auth.login("admin", &old_password).is_ok());
    assert!(state.auth.login("admin", &new_password).is_err());
    let (status, _) = json_request(
        &app,
        "GET",
        "/api/v1/admin/stats",
        vec![("X-Admin-Token", &other_session.token)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn bootstrap_router_serves_admin_console_and_preserves_session_across_db_ready() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("bootstrap_ready.db");

    let config_path = dir.path().join("catalog.toml");
    let (mut cfg, generated) = CatalogConfig::load_or_init(&config_path).unwrap();
    assert!(generated);
    cfg.admin.allow_insecure_http = true;
    let initial_username = cfg.admin.username.clone();
    let initial_password = cfg.admin.password.clone();
    let session_ttl_hours = cfg.admin.session_ttl_hours;
    let store = Arc::new(CatalogConfigStore::new(Some(config_path), cfg));
    let auth = Arc::new(l4a_server::auth::AdminAuthManager::new(
        initial_username.clone(),
        initial_password.clone(),
        session_ttl_hours,
    ));

    let (app, handle) =
        l4a_server::build_bootstrap_router(store.clone(), auth.clone(), "正在建立全文索引 (1/4)…");

    // 1. `/admin/` static console HTML and `/api/v1/health` respond immediately while DB is migrating.
    let (status, _, html_bytes) = raw_request(&app, "GET", "/admin/", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!html_bytes.is_empty());

    let (status, health_bytes) = json_request(&app, "GET", "/api/v1/health", vec![], None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let health_json: serde_json::Value = serde_json::from_slice(&health_bytes).unwrap();
    assert_eq!(health_json["status"], "starting");
    assert_eq!(health_json["phase"], "正在建立全文索引 (1/4)…");

    // 2. Admin can log in during startup migration and observe live migration progress via `/overview`.
    let (status, login_headers, login_bytes) = raw_request(
        &app,
        "POST",
        "/api/v1/admin/auth/login",
        vec![],
        Some(json!({ "username": initial_username, "password": initial_password })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let login_resp: AdminLoginResponse = serde_json::from_slice(&login_bytes).unwrap();
    assert_eq!(login_resp.username, initial_username);
    let cookie = login_headers
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let (status, me_bytes) = json_request(
        &app,
        "GET",
        "/api/v1/admin/auth/me",
        vec![("Cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let me: AdminSessionInfo = serde_json::from_slice(&me_bytes).unwrap();
    assert!(me.authenticated);

    handle.progress().set("正在预热目录统计缓存…");
    let (status, overview_starting_bytes) = json_request(
        &app,
        "GET",
        "/api/v1/admin/overview",
        vec![("Cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let starting_json: serde_json::Value =
        serde_json::from_slice(&overview_starting_bytes).unwrap();
    assert_eq!(starting_json["starting"], true);
    assert!(starting_json["error"]
        .as_str()
        .unwrap_or_default()
        .contains("正在预热目录统计缓存…"));

    // 3. Once DB finishes opening and `mark_ready` is called, the existing cookie works seamlessly.
    let repo = Arc::new(
        ServerRepo::open_with_pool_size_and_progress(&db_path, 2, Some(handle.progress())).unwrap(),
    );
    repo.upsert_item(&sample_item(10_101, "Ready Map", 500, None), false, true)
        .unwrap();
    let _ = repo.stats().unwrap();
    let state = ServerState::with_components_and_auth(
        store,
        repo,
        auth,
        Arc::new(MockWorkshopUpstream::new()),
    );
    handle.mark_ready(state);

    // The explicit index path exercises the asset wildcard even without a frontend build.
    let (status, _, body) = raw_request(&app, "GET", "/admin/index.html", vec![], None).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(body, html_bytes);

    let (status, _, _) = raw_request(&app, "GET", "/admin/assets/missing.js", vec![], None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, overview_ready_bytes) = json_request(
        &app,
        "GET",
        "/api/v1/admin/overview",
        vec![("Cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let overview: CatalogOverviewResponse = serde_json::from_slice(&overview_ready_bytes).unwrap();
    assert_eq!(overview.stats.total_items, 1);

    let (status, health_ready_bytes) =
        json_request(&app, "GET", "/api/v1/health", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let health_ready: serde_json::Value = serde_json::from_slice(&health_ready_bytes).unwrap();
    assert_eq!(health_ready["items"], 1);
}

#[tokio::test]
async fn admin_overview_and_search_bypass_saturated_public_reader_pool() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("isolated_admin_reader.db");

    let mut cfg = CatalogConfig::default();
    cfg.admin.password = "test-admin-password".into();
    cfg.server.db_read_pool_size = 1;
    let store = Arc::new(CatalogConfigStore::new(None, cfg));

    let repo = Arc::new(ServerRepo::open_with_pool_size(&db_path, 1).unwrap());
    repo.upsert_item(
        &sample_item(10_201, "Isolated Admin Item", 1_000, None),
        false,
        true,
    )
    .unwrap();
    let state = ServerState::with_components(
        store,
        Arc::clone(&repo),
        Arc::new(MockWorkshopUpstream::new()),
    );
    let app = build_router(state.clone());

    // Occupy the ONLY public reader slot (`pool_size = 1`).
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let repo_for_public = Arc::clone(&repo);
    let blocked_public_read = tokio::spawn(async move {
        repo_for_public
            .read_async(move |r| {
                let _ = r.get_item(WorkshopId(10_201))?;
                let _ = entered_tx.send(());
                let _ = release_rx.blocking_recv();
                Ok(())
            })
            .await
    });
    entered_rx.await.unwrap();

    // Even with the public reader pool 100% saturated,
    // `/api/v1/admin/overview` and `/api/v1/admin/items/search` must respond promptly.
    let (overview_status, overview_bytes) = tokio::time::timeout(
        std::time::Duration::from_millis(2500),
        json_request(
            &app,
            "GET",
            "/api/v1/admin/overview",
            vec![("X-Admin-Token", "test-admin-password")],
            None,
        ),
    )
    .await
    .expect("admin_overview must not block on public reader pool");
    assert_eq!(overview_status, StatusCode::OK);
    let overview: CatalogOverviewResponse = serde_json::from_slice(&overview_bytes).unwrap();
    assert_eq!(overview.stats.total_items, 1);

    let (search_status, search_bytes) = tokio::time::timeout(
        std::time::Duration::from_millis(2500),
        json_request(
            &app,
            "GET",
            "/api/v1/admin/items/search?q=Isolated",
            vec![("X-Admin-Token", "test-admin-password")],
            None,
        ),
    )
    .await
    .expect("admin_search_items must not starve behind public reader pool");
    assert_eq!(search_status, StatusCode::OK);
    let search_resp: SearchResponse = serde_json::from_slice(&search_bytes).unwrap();
    assert_eq!(search_resp.total, 1);

    let _ = release_tx.send(());
    blocked_public_read.await.unwrap().unwrap();
}
