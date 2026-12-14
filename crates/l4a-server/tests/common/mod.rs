#![allow(dead_code)]

pub mod mcp;
pub mod search;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use chrono::Utc;
use l4a_protocol::{
    MetadataSource, WorkshopFileType, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
    WorkshopPreview,
};
use l4a_server::ServerState;
use tokio::{net::TcpListener, task::JoinHandle};
use tower::ServiceExt;

pub async fn raw_request(
    app: &axum::Router,
    method: &str,
    uri: &str,
    headers: Vec<(&str, &str)>,
    body: Option<serde_json::Value>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut builder = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        builder = builder.header(k, v);
    }
    let req = if let Some(val) = body {
        builder
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&val).unwrap()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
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
    body: Option<serde_json::Value>,
) -> (StatusCode, Vec<u8>) {
    let (status, _, bytes) = raw_request(app, method, uri, headers, body).await;
    (status, bytes)
}

pub async fn request_json<T: serde::de::DeserializeOwned>(
    app: &axum::Router,
    method: &str,
    uri: &str,
    headers: Vec<(&str, &str)>,
    body: Option<serde_json::Value>,
) -> T {
    let (status, bytes) = json_request(app, method, uri, headers, body).await;
    assert_eq!(status, StatusCode::OK, "{method} {uri}");
    serde_json::from_slice(&bytes).unwrap()
}

pub async fn get_json<T: serde::de::DeserializeOwned>(app: &axum::Router, uri: &str) -> T {
    request_json(app, "GET", uri, vec![], None).await
}

pub async fn post_json<T: serde::de::DeserializeOwned>(
    app: &axum::Router,
    uri: &str,
    body: serde_json::Value,
) -> T {
    request_json(app, "POST", uri, vec![], Some(body)).await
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

pub fn catalog_default_state(state: ServerState) -> ServerState {
    state
        .config_store
        .update(|cfg| cfg.search.default_source = l4a_protocol::SearchSource::Catalog)
        .unwrap();
    state
}

pub async fn spawn_test_server(app: axum::Router) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (base_url, task)
}
