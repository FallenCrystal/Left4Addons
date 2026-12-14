#![allow(dead_code)]

use axum::Router;
use chrono::Utc;
use l4a_core::mirror::MirrorRouter;
use l4a_core::workshop::{
    CatalogBackendProvider, DownloadProgress, DownloadRequest, DownloadResult, ResilientDownloader,
    SourceRoutingPolicy, SteamWebApiProvider, WorkshopError, WorkshopProvider, WorkshopResolver,
};
use l4a_protocol::{
    MetadataSource, SearchQuery, SearchSource, WorkshopDependency, WorkshopFileType, WorkshopId,
    WorkshopItemRecord, WorkshopItemStatus,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::timeout;

pub fn test_mirror() -> Arc<MirrorRouter> {
    let mirror = Arc::new(MirrorRouter::empty());
    mirror.set_no_proxy_for_testing(true);
    mirror
}

pub fn test_downloader(cache: &Path) -> ResilientDownloader {
    ResilientDownloader::new(cache, test_mirror())
}

pub fn download_req(
    wid: u64,
    url: impl Into<String>,
    dest_path: PathBuf,
    max_retries: usize,
) -> DownloadRequest {
    DownloadRequest {
        workshop_id: WorkshopId(wid),
        url: url.into(),
        dest_path,
        max_retries,
    }
}

pub async fn dl_ok(dl: &ResilientDownloader, req: &DownloadRequest) -> DownloadResult {
    dl.download(req, tokio_util::sync::CancellationToken::new(), None)
        .await
        .unwrap()
}

pub async fn dl_err(dl: &ResilientDownloader, req: &DownloadRequest) -> WorkshopError {
    dl.download(req, tokio_util::sync::CancellationToken::new(), None)
        .await
        .unwrap_err()
}

pub fn assert_unique_conns(served: &Mutex<Vec<usize>>, expected_total: usize, msg: &str) {
    let conns = served.lock().unwrap();
    assert_eq!(conns.len(), expected_total);
    let unique: HashSet<usize> = conns.iter().copied().collect();
    assert_eq!(unique.len(), 1, "{msg}");
}

pub fn sdk_item(id: u64, title: &str, deps: &[u64]) -> WorkshopItemRecord {
    WorkshopItemRecord {
        workshop_id: WorkshopId::new(id).unwrap(),
        file_type: WorkshopFileType::Item,
        status: WorkshopItemStatus::Active,
        title: title.into(),
        description: None,
        creator_steam_id: None,
        creator_name: None,
        preview_url: None,
        previews: Vec::new(),
        file_url: None,
        file_size: Some(4096),
        time_created: None,
        time_updated: Some(1_700_001_000),
        tags: vec!["Campaigns".into()],
        dependencies: deps
            .iter()
            .map(|&d| WorkshopDependency {
                workshop_id: WorkshopId::new(d).unwrap(),
                title: None,
                required: true,
            })
            .collect(),
        collection_children: Vec::new(),
        subscriptions: None,
        favorites: None,
        source: MetadataSource::SteamworksSdk,
        fetched_at: Utc::now(),
    }
}

pub fn catalog_item_json(id: &str, title: &str, file_url: Option<&str>, source: &str) -> Value {
    let mut item = json!({
        "workshopId": id,
        "fileType": "item",
        "status": "active",
        "title": title,
        "tags": ["Campaigns"],
        "dependencies": [],
        "source": source,
        "fetchedAt": "2026-11-24T00:00:00Z"
    });
    if let Some(url) = file_url {
        item["fileUrl"] = json!(url);
    }
    item
}

pub fn catalog_search_json(items: Vec<Value>, page_size: u64) -> Value {
    json!({
        "items": items.clone(),
        "total": items.len(),
        "page": 1,
        "pageSize": page_size,
        "source": "catalog_server"
    })
}

pub fn steam_details_json(details: Vec<Value>) -> Value {
    json!({ "response": { "publishedfiledetails": details } })
}

pub fn steam_collections_json(details: Vec<Value>) -> Value {
    json!({ "response": { "collectiondetails": details } })
}

pub fn catalog_provider(url: String) -> Arc<dyn WorkshopProvider> {
    Arc::new(CatalogBackendProvider::new(url, test_mirror()))
}

pub fn steam_web_provider(url: String) -> Arc<dyn WorkshopProvider> {
    Arc::new(SteamWebApiProvider::with_base_url(url, test_mirror()))
}

pub fn resolver(providers: Vec<Arc<dyn WorkshopProvider>>) -> WorkshopResolver {
    WorkshopResolver::new(providers, SourceRoutingPolicy::default())
}

pub fn search_q(query: Option<&str>, search_source: Option<SearchSource>) -> SearchQuery {
    SearchQuery {
        query: query.map(str::to_owned),
        search_source,
        ..SearchQuery::default()
    }
}

pub async fn start_router(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

pub fn direct_resource_fingerprint(url: &str) -> String {
    let resource = serde_json::to_vec(&json!([url, null, {}])).unwrap();
    format!("{:x}", Sha256::digest(resource))
}

pub async fn settle_keep_alive_pool() {
    tokio::task::yield_now().await;
    tokio::time::sleep(Duration::from_millis(5)).await;
}

pub fn seed_partial(
    cache: &Path,
    request: &DownloadRequest,
    bytes: &[u8],
    total_size: Option<u64>,
    etag: Option<&str>,
) {
    let wid = request.workshop_id;
    let url = &request.url;
    let dest_file_name = request.dest_path.file_name().unwrap().to_str().unwrap();
    std::fs::create_dir_all(cache).unwrap();
    std::fs::write(cache.join(format!("{wid}.vpk.part")), bytes).unwrap();
    std::fs::write(
        cache.join(format!("{wid}.part.meta.json")),
        serde_json::to_vec(&json!({
            "workshopId": wid.to_string(),
            "resolvedUrl": url,
            "resourceFingerprint": direct_resource_fingerprint(url),
            "destFileName": dest_file_name,
            "totalSize": total_size,
            "etag": etag,
            "lastModified": null
        }))
        .unwrap(),
    )
    .unwrap();
}

pub async fn wait_for_progress(
    samples: &mut mpsc::UnboundedReceiver<DownloadProgress>,
    description: &str,
    matches: impl Fn(&DownloadProgress) -> bool,
) -> DownloadProgress {
    timeout(Duration::from_secs(5), async {
        while let Some(sample) = samples.recv().await {
            if matches(&sample) {
                return sample;
            }
        }
        panic!("progress stream ended before {description}");
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {description}"))
}

pub async fn start_counting_keep_alive_server<F>(handler: F) -> (String, Arc<Mutex<Vec<usize>>>)
where
    F: Fn(&str, &str) -> (u16, &'static str, Vec<u8>) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let next_conn_id = Arc::new(AtomicUsize::new(1));
    let served_conns = Arc::new(Mutex::new(Vec::<usize>::new()));
    let handler = Arc::new(handler);

    let served_conns_bg = Arc::clone(&served_conns);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let conn_id = next_conn_id.fetch_add(1, Ordering::SeqCst);
            let served_conn = Arc::clone(&served_conns_bg);
            let handler_conn = Arc::clone(&handler);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let mut pending = Vec::new();
                loop {
                    let header_end = loop {
                        if let Some(pos) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
                            break Some(pos + 4);
                        }
                        match socket.read(&mut buf).await {
                            Ok(0) | Err(_) => break None,
                            Ok(n) => pending.extend_from_slice(&buf[..n]),
                        }
                    };
                    let Some(end) = header_end else {
                        break;
                    };
                    let header_text = String::from_utf8_lossy(&pending[..end]).into_owned();
                    let mut lines = header_text.lines();
                    let mut parts = lines.next().unwrap_or_default().split_whitespace();
                    let method = parts.next().unwrap_or_default().to_string();
                    let path = parts.next().unwrap_or_default().to_string();
                    let content_length = lines
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    pending.drain(..end);
                    while pending.len() < content_length {
                        match socket.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => pending.extend_from_slice(&buf[..n]),
                        }
                    }
                    pending.drain(..content_length);

                    served_conn.lock().unwrap().push(conn_id);
                    let (status, content_type, body) = handler_conn(&method, &path);
                    let reason = match status {
                        200 => "OK",
                        404 => "Not Found",
                        416 => "Range Not Satisfiable",
                        _ => "Status",
                    };
                    let head = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n",
                        body.len()
                    );
                    if socket.write_all(head.as_bytes()).await.is_err()
                        || socket.write_all(&body).await.is_err()
                    {
                        break;
                    }
                }
            });
        }
    });

    (format!("http://{addr}"), served_conns)
}
