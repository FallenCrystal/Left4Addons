use super::*;
use crate::steam::MockSteamBridge;
use crate::workshop::{SourceRoutingPolicy, WorkshopResolver};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use std::sync::atomic::AtomicUsize;
use tempfile::tempdir;
use tokio::net::TcpListener;

async fn start_test_router(app: Router) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

#[tokio::test]
async fn filter_preview_image_blocks_cross_origin_ssrf_redirects_and_path_escapes() {
    // Private internal service that must NEVER be contacted via redirect.
    let private_hits = Arc::new(AtomicUsize::new(0));
    let private_addr = start_test_router(Router::new().fallback({
        let hits = Arc::clone(&private_hits);
        move || {
            let hits = Arc::clone(&hits);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                "secret"
            }
        }
    }))
    .await;

    // Mirrored Steam CDN fixture: `/ugc/ssrf` redirects to private_addr; `/ugc/same` redirects same-origin.
    let mut jpeg_bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg_bytes)
        .encode(&[255, 0, 0], 1, 1, image::ExtendedColorType::Rgb8)
        .unwrap();
    let jpeg_bytes = Arc::new(jpeg_bytes);
    let images_served = Arc::new(AtomicUsize::new(0));
    let mirror_addr = start_test_router(
        Router::new()
            .route(
                "/ugc/ssrf/cover.jpg",
                get(move || async move {
                    (
                        StatusCode::FOUND,
                        [(
                            header::LOCATION,
                            format!("http://{private_addr}/internal.jpg"),
                        )],
                    )
                }),
            )
            .route(
                "/ugc/same/cover.jpg",
                get(|| async {
                    (
                        StatusCode::FOUND,
                        [(header::LOCATION, "/ugc/same-final/cover.jpg")],
                    )
                }),
            )
            .fallback({
                let jpeg_bytes = Arc::clone(&jpeg_bytes);
                let images_served = Arc::clone(&images_served);
                move || {
                    let jpeg_bytes = Arc::clone(&jpeg_bytes);
                    let images_served = Arc::clone(&images_served);
                    async move {
                        images_served.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            [(header::CONTENT_TYPE, "image/jpeg")],
                            (*jpeg_bytes).clone(),
                        )
                            .into_response()
                    }
                }
            }),
    )
    .await;

    let dir = tempdir().unwrap();
    let loading = dir.path().join("addons");
    fs::create_dir_all(&loading).unwrap();
    let mirror = Arc::new(MirrorRouter::from_rules(vec![serde_json::from_value(
        serde_json::json!({
            "rules": "mirror.cdn.test",
            "target": mirror_addr.to_string(),
        }),
    )
    .unwrap()]));
    mirror.set_no_proxy_for_testing(true);
    let engine = L4aEngine::with_dependencies(
        AppPaths::from_runtime_dir(dir.path().join("runtime")),
        Arc::new(LocalDb::open_in_memory().unwrap()),
        AppConfig {
            loading_dir: loading.to_string_lossy().into_owned(),
            https_only: false,
            ..Default::default()
        },
        mirror,
        Arc::new(MockSteamBridge::new(false)),
        Arc::new(WorkshopResolver::new(
            Vec::new(),
            SourceRoutingPolicy::default(),
        )),
        Arc::new(NullEventSink),
    )
    .unwrap();

    // 1. Cross-origin redirect to an unmirrored private address MUST be rejected before connecting.
    let ssrf_err = crate::filter::evaluator::load_single_image(
        &engine,
        "http://mirror.cdn.test/ugc/ssrf/cover.jpg",
    )
    .await;
    assert!(
        matches!(ssrf_err, Err(CoreError::InvalidInput(_))),
        "cross-origin SSRF redirect must be rejected, got {ssrf_err:?}"
    );
    assert_eq!(
        private_hits.load(Ordering::SeqCst),
        0,
        "private service must never be contacted via filter image redirect"
    );

    // 2. Filtering verifies the same-origin redirect and caches the validated image.
    let cover_url = "http://mirror.cdn.test/ugc/same/cover.jpg";
    engine.fetch_workshop_cover(cover_url).await.unwrap();
    assert_eq!(images_served.load(Ordering::SeqCst), 1);
    for _ in 0..2 {
        let filtered = crate::filter::evaluator::load_single_image(&engine, cover_url)
            .await
            .expect("same-origin redirect on configured mirror should succeed");
        assert!(filtered.starts_with("/9j/"));
        assert_eq!(images_served.load(Ordering::SeqCst), 2);
    }

    // 3. Direct Steam CDN hop escaping cloud.steampowered.com `/ugc/` path or downgrading to HTTP is rejected.
    let bad_path = url::Url::parse("https://cloud.steampowered.com/other/secret.jpg").unwrap();
    let bad_resolved = crate::mirror::ResolvedRequest {
        url: bad_path.to_string(),
        original_host: None,
        headers: HashMap::new(),
        insecure_tls: false,
        matched_rule: false,
    };
    assert!(
        crate::filter::evaluator::validate_filter_image_redirect_hop(&crate::mirror::RedirectHop {
            hop: 1,
            url: &bad_path,
            same_origin: true,
            matched_mirror_rule: false,
            resolved: &bad_resolved,
        })
        .is_err()
    );
}
