mod common;

use axum::http::{header, StatusCode};
use common::{
    admin_hdr, found_obs, get_json, get_status, item_with, json_request, raw_request, request_json,
    sample_item, search::insert_query_items, status_of,
};
use l4a_protocol::{
    AdminLoginResponse, AdminSessionInfo, CatalogOverviewResponse, CatalogSyncStatus,
    SearchResponse, SteamAuthFlowState, SteamAuthFlowStatus, SteamAuthMode, WorkshopId,
};
use l4a_server::{
    build_router,
    config::{CatalogConfig, CatalogConfigStore},
    db::ServerRepo,
    upstream::{
        MockWorkshopUpstream, QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
    },
    ServerState,
};
use serde_json::{json, Value};
use std::sync::Arc;

async fn login_cookie(
    app: &axum::Router,
    username: &str,
    password: &str,
    expect_secure: bool,
) -> (AdminLoginResponse, String) {
    let (status, headers, bytes) = raw_request(
        app,
        "POST",
        "/api/v1/admin/auth/login",
        vec![],
        Some(json!({ "username": username, "password": password })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let set_cookie = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(set_cookie.contains("HttpOnly"));
    assert_eq!(set_cookie.contains("; Secure"), expect_secure);
    (
        serde_json::from_slice(&bytes).unwrap(),
        set_cookie.split(';').next().unwrap().to_string(),
    )
}

#[tokio::test]
async fn admin_session_toml_config_incremental_backfill_and_steam_auth_flows_work() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("catalog.toml");
    let db_path = dir.path().join("catalog.db");

    let (mut cfg, created) = CatalogConfig::load_or_init(&config_path).unwrap();
    assert!(created && config_path.is_file() && cfg.admin.password.starts_with("cat_"));
    cfg.server.db_path = db_path;
    cfg.save_to(&config_path).unwrap();

    let (reloaded, created_again) = CatalogConfig::load_or_init(&config_path).unwrap();
    assert!(!created_again);
    let initial_password = reloaded.admin.password.clone();

    let upstream = Arc::new(MockWorkshopUpstream::new());
    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        "*",
        None,
        2,
        vec![
            found_obs(sample_item(
                7001,
                "Updated Map A",
                5500,
                Some("https://cdn.steamusercontent.com/ugc/7001.vpk"),
            )),
            found_obs(sample_item(
                7002,
                "Updated Map B",
                5400,
                Some("https://cdn.steamusercontent.com/ugc/7002.vpk"),
            )),
        ],
    );
    insert_query_items(
        &upstream,
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        "*",
        Some("cursor_page_2"),
        2,
        vec![found_obs(sample_item(
            7003,
            "Backfill Item",
            4000,
            Some("https://cdn.steamusercontent.com/ugc/7003.vpk"),
        ))],
    );

    let store = Arc::new(CatalogConfigStore::new(Some(config_path.clone()), reloaded));
    let repo = Arc::new(ServerRepo::open(&store.get().server.db_path).unwrap());
    let state = ServerState::with_components(store.clone(), repo, upstream);
    let app = build_router(state.clone());

    let (status, _, html) = raw_request(&app, "GET", "/admin/", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&html).contains("Left4Addons Catalog Console"));

    let empty_app = build_router(ServerState::in_memory("").unwrap());
    assert_eq!(
        get_status(&empty_app, "/api/v1/admin/stats").await,
        StatusCode::SERVICE_UNAVAILABLE
    );

    let (login_resp, cookie_pair) = login_cookie(&app, "admin", &initial_password, true).await;
    let me: AdminSessionInfo = request_json(
        &app,
        "GET",
        "/api/v1/admin/auth/me",
        vec![("Cookie", &cookie_pair)],
        None,
    )
    .await;
    assert!(me.authenticated && me.username.as_deref() == Some("admin"));

    let csrf_token = me.csrf_token.as_deref().unwrap();
    let cookie_write = vec![("Cookie", cookie_pair.as_str()), ("X-L4A-CSRF", csrf_token)];
    for headers in [
        vec![("Cookie", cookie_pair.as_str())],
        vec![
            ("Cookie", cookie_pair.as_str()),
            ("X-L4A-CSRF", "wrong-token"),
        ],
    ] {
        assert_eq!(
            status_of(&app, "POST", "/api/v1/admin/sync/trigger", headers, None).await,
            StatusCode::FORBIDDEN
        );
    }

    let bearer = format!("Bearer {}", login_resp.token);
    let mut sync_patch = json!({
        "enableReadThrough": true, "itemTtlSecs": 600, "listingRecheckTtlSecs": 3600,
        "enableIncrementalSync": true, "incrementalIntervalSecs": 120, "incrementalPagesPerTick": 2,
        "enableBackfill": true, "backfillIntervalSecs": 10, "backfillBatchSize": 25
    });
    let updated: CatalogSyncStatus = request_json(
        &app,
        "PATCH",
        "/api/v1/admin/config/sync",
        vec![("Authorization", &bearer)],
        Some(sync_patch.clone()),
    )
    .await;
    assert_eq!(updated.config.listing_recheck_ttl_secs, 3_600);

    sync_patch
        .as_object_mut()
        .unwrap()
        .remove("listingRecheckTtlSecs");
    sync_patch["incrementalIntervalSecs"] = json!(150);
    let updated: CatalogSyncStatus = request_json(
        &app,
        "PATCH",
        "/api/v1/admin/config/sync",
        vec![("Authorization", &bearer)],
        Some(sync_patch),
    )
    .await;
    assert_eq!(
        (
            updated.config.incremental_interval_secs,
            updated.config.listing_recheck_ttl_secs
        ),
        (150, 3_600)
    );

    let sync_status: CatalogSyncStatus = request_json(
        &app,
        "POST",
        "/api/v1/admin/sync/trigger",
        cookie_write.clone(),
        None,
    )
    .await;
    assert_eq!(
        (
            sync_status.last_incremental_upserted,
            sync_status.high_water_time_updated
        ),
        (2, Some(5500))
    );
    assert_eq!(state.sync.run_backfill_step_once().await.unwrap(), 1);

    let overview: CatalogOverviewResponse = request_json(
        &app,
        "GET",
        "/api/v1/admin/overview",
        vec![("Cookie", &cookie_pair)],
        None,
    )
    .await;
    assert_eq!(
        (
            overview.stats.total_items,
            overview.sync.backfill_cursor.as_deref(),
            overview.sync.backfill_synced_total
        ),
        (3, Some("cursor_page_2"), 1)
    );

    let qr_flow: SteamAuthFlowStatus = request_json(
        &app,
        "POST",
        "/api/v1/admin/steam/auth/qr/start",
        cookie_write.clone(),
        None,
    )
    .await;
    assert_eq!(qr_flow.state, SteamAuthFlowState::WaitingForScan);
    assert!(qr_flow.qr_svg.as_deref().unwrap().contains("<svg"));

    let cred_flow: SteamAuthFlowStatus = request_json(
        &app,
        "POST",
        "/api/v1/admin/steam/auth/credentials",
        cookie_write.clone(),
        Some(json!({ "accountName": "valve_bot", "password": "secret" })),
    )
    .await;
    assert_eq!(cred_flow.state, SteamAuthFlowState::WaitingForCode);

    let guard_done: SteamAuthFlowStatus = request_json(
        &app,
        "POST",
        "/api/v1/admin/steam/auth/guard",
        cookie_write.clone(),
        Some(json!({ "flowId": cred_flow.flow_id, "code": "A1B2C" })),
    )
    .await;
    assert_eq!(guard_done.state, SteamAuthFlowState::Succeeded);
    assert_eq!(state.upstream.status().await.mode, SteamAuthMode::Account);

    assert_eq!(
        status_of(&app, "POST", "/api/v1/admin/auth/password", cookie_write, Some(json!({ "currentPassword": initial_password, "newPassword": "updated-super-strong-pass" }))).await,
        StatusCode::OK
    );

    let (disk_cfg, _) = CatalogConfig::load_or_init(&config_path).unwrap();
    assert_eq!(
        (
            disk_cfg.admin.password.as_str(),
            disk_cfg.sync.item_ttl_secs,
            disk_cfg.sync.listing_recheck_ttl_secs
        ),
        ("updated-super-strong-pass", 600, 3_600)
    );
    assert!(disk_cfg.sync.enable_backfill);

    let too_many: Vec<String> = (1..=201).map(|i| i.to_string()).collect();
    assert_eq!(
        status_of(
            &app,
            "POST",
            "/api/v1/items/batch",
            vec![],
            Some(json!({ "ids": too_many }))
        )
        .await,
        StatusCode::BAD_REQUEST
    );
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
    let store = Arc::new(CatalogConfigStore::new(Some(path), config));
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
    assert_eq!(
        status_of(
            &app,
            "POST",
            "/api/v1/admin/auth/password",
            admin_hdr(&old_password),
            Some(json!({"currentPassword": old_password, "newPassword": new_password}))
        )
        .await,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(store.get().admin.password, old_password);
    assert!(
        state.auth.login("admin", &old_password).is_ok()
            && state.auth.login("admin", &new_password).is_err()
    );
    assert_eq!(
        status_of(
            &app,
            "GET",
            "/api/v1/admin/stats",
            admin_hdr(&other_session.token),
            None
        )
        .await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn bootstrap_router_serves_admin_console_and_preserves_session_across_db_ready() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("bootstrap_ready.db");
    let config_path = dir.path().join("catalog.toml");
    let (mut cfg, generated) = CatalogConfig::load_or_init(&config_path).unwrap();
    assert!(generated);
    cfg.admin.allow_insecure_http = true;
    let (initial_username, initial_password, session_ttl_hours) = (
        cfg.admin.username.clone(),
        cfg.admin.password.clone(),
        cfg.admin.session_ttl_hours,
    );
    let store = Arc::new(CatalogConfigStore::new(Some(config_path), cfg));
    let auth = Arc::new(l4a_server::auth::AdminAuthManager::new(
        initial_username.clone(),
        initial_password.clone(),
        session_ttl_hours,
    ));

    let (app, handle) =
        l4a_server::build_bootstrap_router(store.clone(), auth.clone(), "正在建立全文索引 (1/4)…");

    let (status, _, html_bytes) = raw_request(&app, "GET", "/admin/", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!html_bytes.is_empty());

    let (status, health_bytes) = json_request(&app, "GET", "/api/v1/health", vec![], None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let health_json: Value = serde_json::from_slice(&health_bytes).unwrap();
    assert_eq!(
        (&health_json["status"], &health_json["phase"]),
        (&json!("starting"), &json!("正在建立全文索引 (1/4)…"))
    );

    let (login_resp, cookie) =
        login_cookie(&app, &initial_username, &initial_password, false).await;
    assert_eq!(login_resp.username, initial_username);

    let me: AdminSessionInfo = request_json(
        &app,
        "GET",
        "/api/v1/admin/auth/me",
        vec![("Cookie", &cookie)],
        None,
    )
    .await;
    assert!(me.authenticated);

    handle.progress().set("正在预热目录统计缓存…");
    let (status, overview_bytes) = json_request(
        &app,
        "GET",
        "/api/v1/admin/overview",
        vec![("Cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let starting_json: Value = serde_json::from_slice(&overview_bytes).unwrap();
    assert_eq!(starting_json["starting"], true);
    assert!(starting_json["error"]
        .as_str()
        .unwrap_or_default()
        .contains("正在预热目录统计缓存…"));

    let repo = Arc::new(
        ServerRepo::open_with_pool_size_and_progress(&db_path, 2, Some(handle.progress())).unwrap(),
    );
    repo.upsert_item(&sample_item(10_101, "Ready Map", 500, None), false, true)
        .unwrap();
    let _ = repo.stats().unwrap();
    handle.mark_ready(ServerState::with_components_and_auth(
        store,
        repo,
        auth,
        Arc::new(MockWorkshopUpstream::new()),
    ));

    let (status, _, body) = raw_request(&app, "GET", "/admin/index.html", vec![], None).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(body, html_bytes);
    assert_eq!(
        get_status(&app, "/admin/assets/missing.js").await,
        StatusCode::NOT_FOUND
    );

    let overview: CatalogOverviewResponse = request_json(
        &app,
        "GET",
        "/api/v1/admin/overview",
        vec![("Cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(overview.stats.total_items, 1);
    let health_ready: Value = get_json(&app, "/api/v1/health").await;
    assert_eq!(health_ready["items"], 1);
}

#[tokio::test]
async fn admin_overview_and_search_bypass_saturated_public_reader_pool() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("isolated_admin_reader.db");

    let mut cfg = CatalogConfig::default();
    cfg.admin.password = common::ADMIN_PW.into();
    cfg.server.db_read_pool_size = 1;
    let store = Arc::new(CatalogConfigStore::new(None, cfg));

    let repo = Arc::new(ServerRepo::open_with_pool_size(&db_path, 1).unwrap());
    repo.upsert_item(
        &item_with(10_201, "Isolated Admin Item", |i| {
            i.time_updated = Some(1_000)
        }),
        false,
        true,
    )
    .unwrap();
    let app = build_router(ServerState::with_components(
        store,
        Arc::clone(&repo),
        Arc::new(MockWorkshopUpstream::new()),
    ));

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

    let overview: CatalogOverviewResponse = tokio::time::timeout(
        std::time::Duration::from_millis(2500),
        common::admin_json(&app, "GET", "/api/v1/admin/overview", None),
    )
    .await
    .expect("admin_overview must not block on public reader pool");
    assert_eq!(overview.stats.total_items, 1);

    let search_resp: SearchResponse = tokio::time::timeout(
        std::time::Duration::from_millis(2500),
        common::admin_json(&app, "GET", "/api/v1/admin/items/search?q=Isolated", None),
    )
    .await
    .expect("admin_search_items must not starve behind public reader pool");
    assert_eq!(search_resp.total, 1);

    let _ = release_tx.send(());
    blocked_public_read.await.unwrap().unwrap();
}
