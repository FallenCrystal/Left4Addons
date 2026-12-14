#![allow(dead_code)]

pub mod mcp;
pub mod search;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use chrono::{DateTime, Utc};
use l4a_protocol::{
    AdminItemOverrideRequest, MetadataSource, SearchSource, WorkshopFetchOutcome, WorkshopFileType,
    WorkshopId, WorkshopItemRecord, WorkshopItemStatus, WorkshopPreview,
};
use l4a_server::{
    build_router,
    db::ServerRepo,
    upstream::{MockWorkshopUpstream, WorkshopObservation},
    ServerState,
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::sync::Arc;
use tokio::{net::TcpListener, task::JoinHandle};
use tower::ServiceExt;

pub const ADMIN_PW: &str = "test-admin-password";

pub async fn raw_request(
    app: &axum::Router,
    method: &str,
    uri: &str,
    headers: Vec<(&str, &str)>,
    body: Option<Value>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut builder = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        builder = builder.header(k, v);
    }
    let req = match body {
        Some(val) => builder
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&val).unwrap()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let resp_headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    (status, resp_headers, bytes)
}

pub async fn json_request(
    app: &axum::Router,
    method: &str,
    uri: &str,
    headers: Vec<(&str, &str)>,
    body: Option<Value>,
) -> (StatusCode, Vec<u8>) {
    let (status, _, bytes) = raw_request(app, method, uri, headers, body).await;
    (status, bytes)
}

pub async fn status_of(
    app: &axum::Router,
    method: &str,
    uri: &str,
    headers: Vec<(&str, &str)>,
    body: Option<Value>,
) -> StatusCode {
    json_request(app, method, uri, headers, body).await.0
}

pub async fn get_status(app: &axum::Router, uri: &str) -> StatusCode {
    status_of(app, "GET", uri, vec![], None).await
}

pub async fn admin_status(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> StatusCode {
    status_of(app, method, uri, admin_hdr(ADMIN_PW), body).await
}

pub async fn request_json<T: DeserializeOwned>(
    app: &axum::Router,
    method: &str,
    uri: &str,
    headers: Vec<(&str, &str)>,
    body: Option<Value>,
) -> T {
    let (status, bytes) = json_request(app, method, uri, headers, body).await;
    assert_eq!(status, StatusCode::OK, "{method} {uri}");
    serde_json::from_slice(&bytes).unwrap()
}

pub async fn get_json<T: DeserializeOwned>(app: &axum::Router, uri: &str) -> T {
    request_json(app, "GET", uri, vec![], None).await
}

pub async fn post_json<T: DeserializeOwned>(app: &axum::Router, uri: &str, body: Value) -> T {
    request_json(app, "POST", uri, vec![], Some(body)).await
}

pub async fn admin_json<T: DeserializeOwned>(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> T {
    request_json(app, method, uri, admin_hdr(ADMIN_PW), body).await
}

pub fn admin_hdr(token: &str) -> Vec<(&str, &str)> {
    vec![("X-Admin-Token", token)]
}

pub fn sample_item(
    id: u64,
    title: &str,
    updated: i64,
    file_url: Option<&str>,
) -> WorkshopItemRecord {
    WorkshopItemRecord {
        workshop_id: WorkshopId(id),
        file_type: WorkshopFileType::Item,
        status: WorkshopItemStatus::Active,
        title: title.to_string(),
        description: Some(format!("Description for {title} 100%")),
        creator_steam_id: Some("76561198000000123".to_string()),
        creator_name: Some("Mapper".to_string()),
        preview_url: Some(format!(
            "https://cdn.steamusercontent.com/ugc/{id}_cover.jpg"
        )),
        previews: vec![WorkshopPreview {
            preview_id: Some(format!("p_{id}")),
            url: Some(format!(
                "https://cdn.steamusercontent.com/ugc/{id}_shot1.jpg"
            )),
            youtube_video_id: None,
            preview_type: 0,
        }],
        file_url: file_url.map(str::to_owned),
        file_size: Some(1024 * 1024),
        time_created: Some(1_700_000_000),
        time_updated: Some(updated),
        tags: vec!["Campaigns".to_string(), "Maps".to_string()],
        dependencies: Vec::new(),
        collection_children: Vec::new(),
        subscriptions: Some(500),
        favorites: Some(50),
        source: MetadataSource::SteamKit,
        fetched_at: Utc::now(),
    }
}

pub fn item(id: u64, title: &str) -> WorkshopItemRecord {
    sample_item(id, title, 100, None)
}

pub fn item_with(
    id: u64,
    title: &str,
    f: impl FnOnce(&mut WorkshopItemRecord),
) -> WorkshopItemRecord {
    let mut rec = item(id, title);
    f(&mut rec);
    rec
}

pub fn seed_items(repo: &ServerRepo, items: &[WorkshopItemRecord]) {
    for rec in items {
        repo.upsert_item(rec, false, true).unwrap();
    }
}

pub fn found_obs(item: WorkshopItemRecord) -> WorkshopObservation {
    WorkshopObservation::from(WorkshopFetchOutcome::Found { item })
}

pub fn obs(item: WorkshopItemRecord, listed: bool, appid: Option<u32>) -> WorkshopObservation {
    WorkshopObservation {
        outcome: WorkshopFetchOutcome::Found { item },
        listed,
        consumer_appid: appid,
    }
}

pub fn private_obs(id: u64, observed_at: DateTime<Utc>) -> WorkshopObservation {
    WorkshopObservation {
        outcome: WorkshopFetchOutcome::PrivateOrUnavailable {
            workshop_id: WorkshopId(id),
            source: MetadataSource::SteamKit,
            observed_at,
            reason: None,
        },
        listed: false,
        consumer_appid: None,
    }
}

pub fn removed_obs(id: u64, observed_at: DateTime<Utc>) -> WorkshopObservation {
    WorkshopObservation {
        outcome: WorkshopFetchOutcome::Removed {
            workshop_id: WorkshopId(id),
            source: MetadataSource::SteamKit,
            observed_at,
            reason: None,
        },
        listed: true,
        consumer_appid: None,
    }
}

pub fn override_req(
    status: WorkshopItemStatus,
    title: Option<&str>,
    file_url: Option<&str>,
    reason: Option<&str>,
) -> AdminItemOverrideRequest {
    AdminItemOverrideRequest {
        status,
        title: title.map(str::to_owned),
        description: None,
        file_url: file_url.map(str::to_owned),
        preview_url: None,
        dependencies: None,
        reason: reason.map(str::to_owned),
    }
}

pub fn catalog_default_state(state: ServerState) -> ServerState {
    state
        .config_store
        .update(|cfg| cfg.search.default_source = SearchSource::Catalog)
        .unwrap();
    state
}

pub fn steam_app() -> (ServerState, Arc<MockWorkshopUpstream>, axum::Router) {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state = ServerState::in_memory_with_upstream(ADMIN_PW, upstream.clone()).unwrap();
    let app = build_router(state.clone());
    (state, upstream, app)
}

pub fn catalog_app() -> (ServerState, Arc<MockWorkshopUpstream>, axum::Router) {
    let (state, upstream, _) = steam_app();
    let state = catalog_default_state(state);
    let app = build_router(state.clone());
    (state, upstream, app)
}

pub fn encode_q(q: &str) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", q)
        .finish()
}

pub async fn spawn_test_server(app: axum::Router) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base_url, task)
}
