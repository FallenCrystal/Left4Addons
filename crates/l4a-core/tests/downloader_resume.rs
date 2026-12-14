mod workshop_support;

use axum::{
    http::{
        header::{CONTENT_RANGE, ETAG, RANGE},
        HeaderMap, HeaderValue, StatusCode,
    },
    response::IntoResponse,
    routing::get,
    Router,
};
use l4a_core::workshop::WorkshopError;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use workshop_support::{dl_err, dl_ok, download_req, seed_partial, start_router, test_downloader};

fn sample_payload() -> Vec<u8> {
    (0..1024).map(|i| (i % 251) as u8).collect()
}

async fn start_addon_server(payload: Vec<u8>) -> (String, Arc<AtomicUsize>) {
    let payload_arc = Arc::new(payload);
    let attempts = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route(
            "/addon.vpk",
            get({
                let data = payload_arc.clone();
                move |headers: HeaderMap| {
                    let data = data.clone();
                    async move {
                        let mut out_headers = HeaderMap::new();
                        out_headers.insert(ETAG, HeaderValue::from_static("\"etag-v1\""));
                        if let Some(range) = headers.get(RANGE).and_then(|v| v.to_str().ok()) {
                            let start: usize = range
                                .trim_start_matches("bytes=")
                                .trim_end_matches('-')
                                .parse()
                                .unwrap();
                            if start >= data.len() {
                                return (
                                    StatusCode::RANGE_NOT_SATISFIABLE,
                                    out_headers,
                                    Vec::new(),
                                )
                                    .into_response();
                            }
                            out_headers.insert(
                                CONTENT_RANGE,
                                HeaderValue::from_str(&format!(
                                    "bytes {start}-{}/{}",
                                    data.len() - 1,
                                    data.len()
                                ))
                                .unwrap(),
                            );
                            (
                                StatusCode::PARTIAL_CONTENT,
                                out_headers,
                                data[start..].to_vec(),
                            )
                                .into_response()
                        } else {
                            (StatusCode::OK, out_headers, (*data).clone()).into_response()
                        }
                    }
                }
            }),
        )
        .route(
            "/flaky.vpk",
            get({
                let data = payload_arc;
                let attempts = attempts.clone();
                move || {
                    let data = data.clone();
                    let attempts = attempts.clone();
                    async move {
                        if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                            (StatusCode::INTERNAL_SERVER_ERROR, "transient").into_response()
                        } else {
                            (StatusCode::OK, (*data).clone()).into_response()
                        }
                    }
                }
            }),
        );

    (start_router(app).await, attempts)
}

#[tokio::test]
async fn downloader_resumes_from_partial_with_matching_strong_etag() {
    let payload = sample_payload();
    let (base_url, _) = start_addon_server(payload.clone()).await;
    let dir = tempdir().unwrap();
    let cache_dir = dir.path().join("cache");
    let req = download_req(
        777,
        format!("{base_url}/addon.vpk"),
        dir.path().join("loading/777.vpk"),
        1,
    );
    seed_partial(
        &cache_dir,
        &req,
        &payload[..300],
        Some(payload.len() as u64),
        Some("\"etag-v1\""),
    );

    let res = dl_ok(&test_downloader(&cache_dir), &req).await;
    assert_eq!(res.resumed_from, 300);
    assert_eq!(std::fs::read(&req.dest_path).unwrap(), payload);
}

#[tokio::test]
async fn downloader_restarts_when_etag_mismatches_or_was_unquoted() {
    let payload = sample_payload();
    let (base_url, _) = start_addon_server(payload.clone()).await;
    let dir = tempdir().unwrap();
    let cache_dir = dir.path().join("cache");
    let downloader = test_downloader(&cache_dir);
    let url = format!("{base_url}/addon.vpk");

    for (id, etag, max_retries) in [(778, "\"etag-old\"", 0), (782, "etag-stale", 1)] {
        let req = download_req(
            id,
            url.clone(),
            dir.path().join(format!("loading/{id}.vpk")),
            max_retries,
        );
        seed_partial(
            &cache_dir,
            &req,
            &payload[..200],
            Some(payload.len() as u64),
            Some(etag),
        );
        let result = dl_ok(&downloader, &req).await;
        assert_eq!(result.resumed_from, 0);
        assert_eq!(std::fs::read(&req.dest_path).unwrap(), payload);
        assert!(!cache_dir.join(format!("{id}.vpk.part")).exists());
    }
}

#[tokio::test]
async fn downloader_retries_transient_server_errors() {
    let payload = sample_payload();
    let (base_url, attempts) = start_addon_server(payload.clone()).await;
    let dir = tempdir().unwrap();
    let req = download_req(
        779,
        format!("{base_url}/flaky.vpk"),
        dir.path().join("loading/779.vpk"),
        2,
    );
    dl_ok(&test_downloader(&dir.path().join("cache")), &req).await;
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(std::fs::read(&req.dest_path).unwrap(), payload);
}

#[tokio::test]
async fn downloader_aborts_immediately_when_cancelled() {
    let (base_url, _) = start_addon_server(sample_payload()).await;
    let dir = tempdir().unwrap();
    let token = CancellationToken::new();
    token.cancel();
    let err = test_downloader(&dir.path().join("cache"))
        .download(
            &download_req(
                780,
                format!("{base_url}/addon.vpk"),
                dir.path().join("loading/780.vpk"),
                1,
            ),
            token,
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, WorkshopError::Cancelled));
}

#[tokio::test]
async fn downloader_recovers_from_416_on_oversized_partial() {
    let payload = sample_payload();
    let (base_url, _) = start_addon_server(payload.clone()).await;
    let dir = tempdir().unwrap();
    let cache_dir = dir.path().join("cache");
    let req = download_req(
        781,
        format!("{base_url}/addon.vpk"),
        dir.path().join("loading/781.vpk"),
        1,
    );
    seed_partial(
        &cache_dir,
        &req,
        &vec![9u8; 2000],
        Some(payload.len() as u64),
        Some("\"etag-v1\""),
    );
    let res = dl_ok(&test_downloader(&cache_dir), &req).await;
    assert_eq!(res.resumed_from, 0);
    assert_eq!(std::fs::read(&req.dest_path).unwrap(), payload);
}

#[tokio::test]
async fn downloader_rejects_truncated_body_before_promoting_destination() {
    let trunc_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let trunc_addr = trunc_listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = trunc_listener.accept().await {
            let _ = stream.read(&mut [0u8; 512]).await;
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n")
                .await;
            let _ = stream.write_all(&[1u8; 200]).await;
            let _ = stream.shutdown().await;
        }
    });

    let dir = tempdir().unwrap();
    let req = download_req(
        783,
        format!("http://{trunc_addr}/truncated.vpk"),
        dir.path().join("loading/783.vpk"),
        0,
    );
    let err = dl_err(&test_downloader(&dir.path().join("cache")), &req).await;
    assert!(matches!(err, WorkshopError::Network(_)));
    assert!(!req.dest_path.exists());
}

#[tokio::test]
async fn downloader_preserves_partial_when_resume_returns_no_content() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let base_url = start_router(Router::new().route(
        "/addon.vpk",
        get(move |headers: HeaderMap| {
            let attempt = attempts.fetch_add(1, Ordering::SeqCst);
            async move {
                assert_eq!(headers.get(RANGE).unwrap(), "bytes=3-");
                if attempt == 0 {
                    StatusCode::NO_CONTENT.into_response()
                } else {
                    (
                        StatusCode::PARTIAL_CONTENT,
                        [(CONTENT_RANGE, "bytes 3-5/*"), (ETAG, "\"v1\"")],
                        "def",
                    )
                        .into_response()
                }
            }
        }),
    ))
    .await;

    let dir = tempdir().unwrap();
    let downloader = test_downloader(dir.path());
    let request = download_req(
        1,
        format!("{base_url}/addon.vpk"),
        dir.path().join("addon.vpk"),
        0,
    );
    seed_partial(dir.path(), &request, b"abc", Some(6), Some("\"v1\""));
    let partial_path = dir.path().join("1.vpk.part");
    let meta_path = dir.path().join("1.part.meta.json");
    let meta = std::fs::read(&meta_path).unwrap();

    let err = dl_err(&downloader, &request).await;
    assert!(matches!(err, WorkshopError::HttpStatus { status: 204, .. }));
    assert_eq!(std::fs::read(&partial_path).unwrap(), b"abc");
    assert_eq!(std::fs::read(&meta_path).unwrap(), meta);
    assert!(!request.dest_path.exists());

    let result = dl_ok(&downloader, &request).await;
    assert_eq!(result.resumed_from, 3);
    assert_eq!(std::fs::read(&request.dest_path).unwrap(), b"abcdef");
}
