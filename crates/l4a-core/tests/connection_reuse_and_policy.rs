mod workshop_support;

use l4a_core::workshop::{
    CatalogBackendProvider, ResilientDownloader, SteamWebApiProvider, WorkshopError,
    WorkshopProvider,
};
use l4a_protocol::{SearchQuery, WorkshopId};
use serde_json::json;
use std::sync::Arc;
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;
use workshop_support::{
    assert_unique_conns, catalog_item_json, catalog_search_json, download_req, seed_partial,
    settle_keep_alive_pool, start_counting_keep_alive_server, steam_collections_json,
    steam_details_json, test_downloader, test_mirror,
};

#[tokio::test]
async fn catalog_backend_reuses_tcp_keep_alive_connections() {
    let (catalog_url, catalog_served) =
        start_counting_keep_alive_server(|method, path| match (method, path) {
            ("POST", "/api/v1/items/batch") => (
                200,
                "application/json",
                serde_json::to_vec(&json!({
                    "items": [catalog_item_json("101", "Pooled Map", None, "catalog_server")],
                    "missingIds": []
                }))
                .unwrap(),
            ),
            ("GET", "/api/v1/collections/202") => (
                200,
                "application/json",
                serde_json::to_vec(&json!({
                    "collectionId": "202",
                    "status": "active",
                    "title": "Pooled Collection",
                    "childIds": [],
                    "items": [],
                    "source": "catalog_server",
                    "fetchedAt": "2026-11-24T00:00:00Z"
                }))
                .unwrap(),
            ),
            ("GET", p) if p.starts_with("/api/v1/items/search") => (
                200,
                "application/json",
                serde_json::to_vec(&catalog_search_json(vec![], 30)).unwrap(),
            ),
            _ => (404, "text/plain", b"not found".to_vec()),
        })
        .await;

    let catalog = CatalogBackendProvider::new(catalog_url, test_mirror());
    assert_eq!(
        catalog.fetch_items(&[WorkshopId(101)]).await.unwrap().len(),
        1
    );
    settle_keep_alive_pool().await;
    assert_eq!(
        catalog
            .fetch_collection(WorkshopId(202))
            .await
            .unwrap()
            .collection_id,
        WorkshopId(202)
    );
    settle_keep_alive_pool().await;
    assert_eq!(
        catalog.search(&SearchQuery::default()).await.unwrap().total,
        0
    );

    assert_unique_conns(
        &catalog_served,
        3,
        "CatalogBackendProvider should reuse one serving TCP connection across batch, collection, and search",
    );
}

#[tokio::test]
async fn steam_web_api_reuses_tcp_keep_alive_connections() {
    let (steam_url, steam_served) = start_counting_keep_alive_server(|_, path| match path {
        "/ISteamRemoteStorage/GetCollectionDetails/v1/" => (
            200,
            "application/json",
            serde_json::to_vec(&steam_collections_json(vec![json!({
                "publishedfileid": "300",
                "result": 1,
                "children": [{"publishedfileid": "301"}]
            })]))
            .unwrap(),
        ),
        "/ISteamRemoteStorage/GetPublishedFileDetails/v1/" => (
            200,
            "application/json",
            serde_json::to_vec(&steam_details_json(vec![
                json!({"publishedfileid": "300", "result": 1, "title": "Collection 300"}),
                json!({"publishedfileid": "301", "result": 1, "title": "Item 301"}),
            ]))
            .unwrap(),
        ),
        _ => (404, "text/plain", b"not found".to_vec()),
    })
    .await;

    let steam = SteamWebApiProvider::with_base_url(steam_url, test_mirror());
    let col = steam.fetch_collection(WorkshopId(300)).await.unwrap();
    assert_eq!(col.items.len(), 1);
    settle_keep_alive_pool().await;
    assert_eq!(
        steam.fetch_items(&[WorkshopId(301)]).await.unwrap().len(),
        2
    );

    assert_unique_conns(
        &steam_served,
        3,
        "SteamWebApiProvider should reuse one serving TCP connection across collection and item calls",
    );
}

#[tokio::test]
async fn downloader_reuses_tcp_keep_alive_connections() {
    let (cdn_url, cdn_served) = start_counting_keep_alive_server(|_, _| {
        (200, "application/octet-stream", b"vpk-bytes".to_vec())
    })
    .await;
    let dir = tempdir().unwrap();
    let downloader = test_downloader(&dir.path().join("cache"));
    for id in [401u64, 402u64] {
        let res = downloader
            .download(
                &download_req(
                    id,
                    format!("{cdn_url}/ugc/{id}.vpk"),
                    dir.path().join(format!("{id}.vpk")),
                    0,
                ),
                CancellationToken::new(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(res.bytes_written, 9);
        settle_keep_alive_pool().await;
    }

    assert_unique_conns(
        &cdn_served,
        2,
        "ResilientDownloader should reuse one serving TCP connection across sequential downloads",
    );
}

#[tokio::test]
async fn downloader_416_restart_respects_live_https_only_toggle() {
    let dl_mirror = test_mirror();
    let dl_mirror_flip = Arc::clone(&dl_mirror);
    let (dl_url, dl_served) = start_counting_keep_alive_server(move |_, _| {
        dl_mirror_flip.set_https_only(true);
        (416, "text/plain", b"range not satisfiable".to_vec())
    })
    .await;

    let dir = tempdir().unwrap();
    let cache_dir = dir.path().join("cache");
    let req = download_req(
        555,
        format!("{dl_url}/ugc/555.vpk"),
        dir.path().join("555.vpk"),
        0,
    );
    seed_partial(
        &cache_dir,
        &req,
        b"stale-partial",
        Some(100),
        Some("\"v1\""),
    );

    let dl_err = ResilientDownloader::new(&cache_dir, dl_mirror)
        .download(&req, CancellationToken::new(), None)
        .await
        .expect_err("416 restart must fail after https_only is enabled mid-flight");
    assert!(matches!(dl_err, WorkshopError::Network(_)));
    assert_eq!(
        dl_served.lock().unwrap().len(),
        1,
        "downloader must not issue a plain-HTTP 416 restart once https_only is enabled"
    );
}

#[tokio::test]
async fn steam_web_api_batches_respect_live_https_only_toggle() {
    let api_mirror = test_mirror();
    let api_mirror_flip = Arc::clone(&api_mirror);
    let (api_url, api_served) = start_counting_keep_alive_server(move |_, _| {
        api_mirror_flip.set_https_only(true);
        (
            200,
            "application/json",
            serde_json::to_vec(&steam_details_json(vec![])).unwrap(),
        )
    })
    .await;

    let provider = SteamWebApiProvider::with_base_url(api_url, api_mirror);
    let ids: Vec<WorkshopId> = (1..=105).map(WorkshopId).collect();
    let api_err = provider
        .fetch_items(&ids)
        .await
        .expect_err("second Steam Web API batch must fail after https_only is enabled");
    assert!(matches!(api_err, WorkshopError::Network(_)));
    assert_eq!(
        api_served.lock().unwrap().len(),
        1,
        "second Steam Web API batch must not be sent over plain HTTP once https_only is enabled"
    );
}
