#[allow(dead_code)]
mod support;

use axum::{
    extract::State as AxumState,
    http::{header, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use image::{ImageBuffer, Rgb};
use l4a_core::db::LocalDb;
use l4a_core::mirror::MirrorRouter;
use l4a_core::steam::MockSteamBridge;
use l4a_core::workshop::{SourceRoutingPolicy, SteamBridgeProvider, WorkshopResolver};
use l4a_core::{AppPaths, EventSink, L4aEngine, NullEventSink};
use l4a_protocol::{
    AppConfig, ClientFilterConfig, ClientFilterSourceMode, CoreEvent, ExclusionDisplayLevel,
    FilterDecisionSource, FilterEvaluationBatchResponse, FilterEvaluationTarget, FilterItemVerdict,
    FilterPredictRequest, FilterProbabilities, FilterTargetOutcome, LocalFilterServiceState,
    RawFilterPredictRequest, UpsertFilterExclusionRequest,
};
use serde_json::{json, Value};
use std::io::Cursor;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tempfile::tempdir;
use tokio::net::TcpListener;

use support::{create_test_vpk, make_engine, make_engine_with_events, RecordedEvents};

fn python_executable() -> &'static str {
    for candidate in ["python3", "python"] {
        if Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|out| out.status.success())
        {
            return candidate;
        }
    }
    panic!("python3 or python is required for stdio filter integration tests")
}

fn unwrap_verdicts(batch: FilterEvaluationBatchResponse) -> Vec<FilterItemVerdict> {
    assert!(
        batch.policy_signature.starts_with("pol_"),
        "expected canonical policy_signature starting with pol_, got {}",
        batch.policy_signature
    );
    batch
        .items
        .into_iter()
        .map(|item| match item.outcome {
            FilterTargetOutcome::Completed { verdict, complete } => {
                assert_eq!(verdict.complete, complete);
                verdict
            }
            FilterTargetOutcome::Failed { error } => {
                panic!(
                    "expected target {} to succeed, failed with: {error}",
                    item.target_key
                )
            }
        })
        .collect()
}

fn make_tiny_jpeg(r: u8, g: u8, b: u8) -> Vec<u8> {
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_pixel(4, 4, Rgb([r, g, b]));
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, image::ImageFormat::Jpeg).unwrap();
    cursor.into_inner()
}

#[derive(Default)]
struct MockFilterState {
    predict_calls: AtomicUsize,
    img1_bytes: Vec<u8>,
    img2_bytes: Vec<u8>,
}

#[tokio::test]
async fn evaluator_direct_flag_modality_subdivision_and_cache_end_to_end() {
    let img1 = make_tiny_jpeg(20, 180, 40); // safe green image
    let img2 = make_tiny_jpeg(240, 20, 180); // sensitive image
    let img2_b64 = STANDARD.encode(&img2);

    let mock_state = Arc::new(MockFilterState {
        img1_bytes: img1.clone(),
        img2_bytes: img2.clone(),
        ..Default::default()
    });

    let state_for_predict = mock_state.clone();
    let img2_b64_pred = img2_b64.clone();
    let predict_handler = move |AxumState(st): AxumState<Arc<MockFilterState>>,
                                Json(req): Json<FilterPredictRequest>| async move {
        st.predict_calls.fetch_add(1, Ordering::SeqCst);
        let title = req.title.unwrap_or_default();

        let probs = if title.contains("[LOW]") {
            FilterProbabilities {
                prob: 0.05,
                gore_prob: 0.01,
                nsfw_prob: 0.04,
                text_prob: Some(0.03),
                title_prob: Some(0.02),
                description_prob: Some(0.02),
                image_prob: Some(0.04),
                per_image_probs: vec![0.04],
                ..Default::default()
            }
        } else if title.contains("[HIGH_IMG_ONLY]") {
            FilterProbabilities {
                prob: 0.89,
                gore_prob: 0.02,
                nsfw_prob: 0.88,
                text_prob: Some(0.03),
                title_prob: Some(0.02),
                description_prob: Some(0.02),
                image_prob: Some(0.89),
                image_gore_prob: Some(0.02),
                image_nsfw_prob: Some(0.88),
                per_image_probs: vec![0.89],
                ..Default::default()
            }
        } else if title.contains("[HIGH_TXT_ONLY]") {
            FilterProbabilities {
                prob: 0.91,
                gore_prob: 0.01,
                nsfw_prob: 0.90,
                text_prob: Some(0.91),
                text_gore_prob: Some(0.01),
                text_nsfw_prob: Some(0.90),
                title_prob: Some(0.88),
                description_prob: Some(0.04),
                image_prob: Some(0.02),
                per_image_probs: vec![0.02],
                ..Default::default()
            }
        } else if title.contains("[MULTI_IMG]") {
            let per_img: Vec<f32> = req
                .images_base64
                .iter()
                .map(|b64| if b64 == &img2_b64_pred { 0.92 } else { 0.03 })
                .collect();
            FilterProbabilities {
                prob: 0.92,
                gore_prob: 0.02,
                nsfw_prob: 0.91,
                text_prob: Some(0.02),
                title_prob: Some(0.02),
                description_prob: Some(0.01),
                image_prob: Some(0.92),
                per_image_probs: per_img,
                ..Default::default()
            }
        } else {
            FilterProbabilities::default()
        };

        Json(probs)
    };

    let img1_route_state = mock_state.clone();
    let img2_route_state = mock_state.clone();

    let app = Router::new()
        .route("/api/v1/filter/predict", post(predict_handler))
        .route(
            "/img/safe.jpg",
            get(move || {
                let bytes = img1_route_state.img1_bytes.clone();
                async move {
                    (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "image/jpeg")],
                        bytes,
                    )
                        .into_response()
                }
            }),
        )
        .route(
            "/img/nsfw.jpg",
            get(move || {
                let bytes = img2_route_state.img2_bytes.clone();
                async move {
                    (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "image/jpeg")],
                        bytes,
                    )
                        .into_response()
                }
            }),
        )
        .with_state(state_for_predict);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();

    let cfg = AppConfig {
        loading_dir: loading_dir.to_str().unwrap().into(),
        https_only: false,
        filter: ClientFilterConfig {
            enabled: true,
            mode: ClientFilterSourceMode::CustomEndpoint,
            custom_endpoint_url: Some(base_url.clone()),
            enable_direct_flag: true,
            flag_threshold: 0.72,
            subdivide_modalities: true,
            modality_threshold: 0.30,
            ..Default::default()
        },
        ..Default::default()
    };

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_events(
        dir.path(),
        cfg,
        Arc::new(MockSteamBridge::new(false)),
        events.clone(),
    );
    engine.set_allow_loopback_image_urls_for_testing(true);

    let safe_img_url = format!("{base_url}/img/safe.jpg");
    let nsfw_img_url = format!("{base_url}/img/nsfw.jpg");

    // 1. Low score < flag_threshold -> ModelSafe
    let low_verdicts = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:1001".into(),
                addon_id: None,
                workshop_id: None,
                title: "[LOW] Normal Campaign Map".into(),
                description: Some("A regular 4-chapter co-op campaign".into()),
                tags: vec!["Campaign".into()],
                image_sources: vec![safe_img_url.clone()],
                revision_hint: None,
                bypass_cache: false,
            }])
            .await
            .unwrap(),
    );
    assert_eq!(low_verdicts.len(), 1);
    assert!(!low_verdicts[0].flagged);
    assert_eq!(
        low_verdicts[0].decision_source,
        FilterDecisionSource::ModelSafe
    );

    // 2. High score >= flag_threshold -> ModelDirectFlag + Image-only subdivision
    let high_img_verdicts = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:1002".into(),
                addon_id: None,
                workshop_id: None,
                title: "[HIGH_IMG_ONLY] innocuous skin name".into(),
                description: Some("clean text description".into()),
                tags: vec!["Survivors".into()],
                image_sources: vec![nsfw_img_url.clone()],
                revision_hint: None,
                bypass_cache: false,
            }])
            .await
            .unwrap(),
    );
    assert!(high_img_verdicts[0].flagged);
    assert_eq!(
        high_img_verdicts[0].decision_source,
        FilterDecisionSource::ModelDirectFlag
    );
    assert!(high_img_verdicts[0].image_sensitive);
    assert!(!high_img_verdicts[0].text_sensitive);
    assert_eq!(high_img_verdicts[0].evaluated_image_indices, vec![0]);
    assert_eq!(high_img_verdicts[0].sensitive_image_indices, vec![0]);

    // 3. Modality subdivision: text-only sensitive & multi-image specific index
    let sub_verdicts = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![
                FilterEvaluationTarget {
                    target_key: "ws:1005".into(),
                    addon_id: None,
                    workshop_id: None,
                    title: "[HIGH_TXT_ONLY] Explicit R18 Title".into(),
                    description: Some("Innocent body text".into()),
                    tags: vec!["Skin".into()],
                    image_sources: vec![safe_img_url.clone()],
                    revision_hint: None,
                    bypass_cache: false,
                },
                FilterEvaluationTarget {
                    target_key: "ws:1006".into(),
                    addon_id: None,
                    workshop_id: None,
                    title: "[MULTI_IMG] Pack With Mixed Screenshots".into(),
                    description: Some("Pack of textures".into()),
                    tags: vec!["Skin".into()],
                    image_sources: vec![safe_img_url.clone(), nsfw_img_url.clone()],
                    revision_hint: None,
                    bypass_cache: false,
                },
            ])
            .await
            .unwrap(),
    );

    // Text-only item
    assert!(sub_verdicts[0].flagged);
    assert!(sub_verdicts[0].text_sensitive);
    assert!(sub_verdicts[0].title_sensitive);
    assert!(!sub_verdicts[0].description_sensitive);
    assert!(!sub_verdicts[0].image_sensitive);
    assert!(sub_verdicts[0].sensitive_image_indices.is_empty());

    // Multi-image item: ONLY index 1 is sensitive!
    assert!(sub_verdicts[1].flagged);
    assert!(!sub_verdicts[1].text_sensitive);
    assert!(sub_verdicts[1].image_sensitive);
    assert_eq!(sub_verdicts[1].evaluated_image_indices, vec![0, 1]);
    assert_eq!(sub_verdicts[1].sensitive_image_indices, vec![1]);

    // 4. SQLite cache hit verification & clear_filter_cache
    let calls_before_cached = mock_state.predict_calls.load(Ordering::SeqCst);
    let cached_again = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:1006".into(),
                addon_id: None,
                workshop_id: None,
                title: "[MULTI_IMG] Pack With Mixed Screenshots".into(),
                description: Some("Pack of textures".into()),
                tags: vec!["Skin".into()],
                image_sources: vec![safe_img_url, nsfw_img_url],
                revision_hint: None,
                bypass_cache: false,
            }])
            .await
            .unwrap(),
    );
    assert_eq!(cached_again[0].sensitive_image_indices, vec![1]);
    assert_eq!(
        mock_state.predict_calls.load(Ordering::SeqCst),
        calls_before_cached
    );

    assert_eq!(engine.snapshot().unwrap().cached_filter_verdicts.len(), 4);
    assert_eq!(engine.clear_filter_cache().unwrap().count, 4);
}

#[test]
fn library_exclusions_and_vpk_fingerprint_invalidation() {
    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();

    let vpk_path = loading_dir.join("123456.vpk");
    create_test_vpk(
        &vpk_path,
        "Trusted Survivor Skin",
        "Mapper",
        false,
        None,
        b"v1-original-payload",
    );

    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    );

    let snap1 = engine.scan().unwrap();
    assert_eq!(snap1.addons.len(), 1);
    let addon = &snap1.addons[0];
    let hash_v1 = addon.content_hash.clone().expect("installed VPK has hash");

    let snap_with_excl = engine
        .upsert_filter_exclusion(UpsertFilterExclusionRequest {
            addon_id: addon.id.clone(),
            display_level: ExclusionDisplayLevel::BlurImage,
            bind_fingerprint: Some(true),
            note: Some("Safe skin verified manually".into()),
        })
        .unwrap();

    assert_eq!(snap_with_excl.filter_exclusions.len(), 1);
    let excl = &snap_with_excl.filter_exclusions[0];
    assert_eq!(excl.addon_id, addon.id);
    assert_eq!(excl.display_level, ExclusionDisplayLevel::BlurImage);
    assert!(excl.bind_fingerprint);
    assert_eq!(excl.bound_fingerprint.as_deref(), Some(hash_v1.as_str()));
    assert_eq!(excl.current_fingerprint.as_deref(), Some(hash_v1.as_str()));
    assert!(excl.fingerprint_valid);

    // Replace VPK on disk with modified content (different size & hash) and rescan
    create_test_vpk(
        &vpk_path,
        "Trusted Survivor Skin",
        "Mapper",
        false,
        None,
        b"v2-modified-payload-with-different-bytes",
    );

    let snap_after_modify = engine.scan().unwrap();
    assert_eq!(snap_after_modify.filter_exclusions.len(), 1);
    let invalidated = &snap_after_modify.filter_exclusions[0];
    assert_eq!(
        invalidated.bound_fingerprint.as_deref(),
        Some(hash_v1.as_str())
    );
    assert_ne!(
        invalidated.current_fingerprint,
        invalidated.bound_fingerprint
    );
    assert!(
        !invalidated.fingerprint_valid,
        "modifying VPK on disk must invalidate fingerprint-bound exclusion"
    );

    let display_edit = engine
        .upsert_filter_exclusion(UpsertFilterExclusionRequest {
            addon_id: invalidated.addon_id.clone(),
            display_level: ExclusionDisplayLevel::HideText,
            bind_fingerprint: None,
            note: invalidated.note.clone(),
        })
        .unwrap();
    let edited = &display_edit.filter_exclusions[0];
    assert_eq!(edited.display_level, ExclusionDisplayLevel::HideText);
    assert!(edited.bind_fingerprint);
    assert!(!edited.fingerprint_valid);
    assert_eq!(edited.bound_fingerprint, invalidated.bound_fingerprint);

    let snap_deleted = engine.delete_filter_exclusion(&addon.id).unwrap();
    assert!(snap_deleted.filter_exclusions.is_empty());
}

#[tokio::test]
async fn custom_endpoint_raw_predict_fallback_and_unimodal_followup() {
    let img_safe = make_tiny_jpeg(10, 200, 10);
    let img_nsfw = make_tiny_jpeg(220, 10, 200);
    let img_nsfw_b64 = STANDARD.encode(&img_nsfw);
    let img_safe_data_url = format!("data:image/jpeg;base64,{}", STANDARD.encode(&img_safe));
    let img_nsfw_data_url = format!("data:image/jpeg;base64,{img_nsfw_b64}");

    let raw_calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = raw_calls.clone();
    // Raw Left4Filters /predict server: does NOT expose /api/v1/filter/predict and returns ONLY {prob, gore_prob, nsfw_prob}
    let app = Router::new().route(
        "/predict",
        post(move |Json(req): Json<RawFilterPredictRequest>| {
            let calls_ref = calls_ref.clone();
            let img_nsfw_b64 = img_nsfw_b64.clone();
            async move {
                calls_ref.fetch_add(1, Ordering::SeqCst);
                let has_nsfw_img = req.images_base64.iter().any(|b| b == &img_nsfw_b64);
                let p = if has_nsfw_img { 0.87 } else { 0.03 };
                Json(json!({
                    "prob": p,
                    "gore_prob": 0.01,
                    "nsfw_prob": p,
                }))
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();

    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            https_only: true, // Loopback custom endpoint must still work with https_only=true
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(format!("http://{addr}")),
                subdivide_modalities: true,
                modality_threshold: 0.30,
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    );

    let verdicts = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:9001".into(),
                addon_id: None,
                workshop_id: None,
                title: "Clean Survivor Title".into(),
                description: Some("Clean description".into()),
                tags: vec!["Survivors".into()],
                image_sources: vec![img_safe_data_url, img_nsfw_data_url],
                revision_hint: None,
                bypass_cache: false,
            }])
            .await
            .unwrap(),
    );

    assert_eq!(verdicts.len(), 1);
    assert!(verdicts[0].flagged);
    assert!(!verdicts[0].text_sensitive);
    assert!(verdicts[0].image_sensitive);
    assert_eq!(verdicts[0].evaluated_image_indices, vec![0, 1]);
    assert_eq!(verdicts[0].sensitive_image_indices, vec![1]);
    // 1 joint call + follow-up text/title/desc + 2 per-image calls >= 4
    assert!(raw_calls.load(Ordering::SeqCst) >= 4);
}

#[tokio::test]
async fn oversized_preview_images_are_downscaled_before_reaching_the_filter() {
    // Wider than the runner's 4096 px cap, which Pillow would reject as a decompression bomb.
    let big: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_pixel(5000, 400, Rgb([30, 60, 90]));
    let mut png = Cursor::new(Vec::new());
    big.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let big_data_url = format!(
        "data:image/png;base64,{}",
        STANDARD.encode(png.into_inner())
    );

    let seen_sizes = Arc::new(Mutex::new(Vec::<(u32, u32)>::new()));
    let seen_ref = seen_sizes.clone();
    let app = Router::new().route(
        "/predict",
        post(move |Json(req): Json<RawFilterPredictRequest>| {
            let seen_ref = seen_ref.clone();
            async move {
                for b64 in &req.images_base64 {
                    let bytes = STANDARD.decode(b64).unwrap();
                    let img = image::load_from_memory(&bytes).unwrap();
                    seen_ref.lock().unwrap().push((img.width(), img.height()));
                }
                Json(json!({ "prob": 0.02, "gore_prob": 0.01, "nsfw_prob": 0.02 }))
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();
    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(format!("http://{addr}")),
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    );

    let verdicts = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:9002".into(),
                addon_id: None,
                workshop_id: None,
                title: "Huge Screenshot Map".into(),
                description: None,
                tags: Vec::new(),
                image_sources: vec![big_data_url],
                revision_hint: None,
                bypass_cache: false,
            }])
            .await
            .unwrap(),
    );

    assert_eq!(verdicts.len(), 1);
    assert!(verdicts[0].complete, "oversized image must not be dropped");
    assert_eq!(verdicts[0].evaluated_image_indices, vec![0]);
    let seen = seen_sizes.lock().unwrap().clone();
    assert!(!seen.is_empty());
    assert!(
        seen.iter().all(|&size| size == (4096, 327)),
        "filter received images outside the runner limits: {seen:?}"
    );
}

#[tokio::test]
async fn direct_flag_disabled_returns_model_safe() {
    let app = Router::new().route(
        "/api/v1/filter/predict",
        post(|Json(_req): Json<FilterPredictRequest>| async move {
            Json(FilterProbabilities {
                prob: 0.96,
                gore_prob: 0.02,
                nsfw_prob: 0.96,
                text_prob: Some(0.96),
                title_prob: Some(0.96),
                ..Default::default()
            })
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();

    // enable_direct_flag = false -> must return ModelSafe even at prob=0.96
    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            https_only: false,
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(base_url),
                enable_direct_flag: false,
                flag_threshold: 0.72,
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    );

    let direct_off = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:2001".into(),
                addon_id: None,
                workshop_id: None,
                title: "[DIRECT_OFF] High Score Mod".into(),
                description: None,
                tags: vec![],
                image_sources: vec![],
                revision_hint: None,
                bypass_cache: false,
            }])
            .await
            .unwrap(),
    );
    assert!(!direct_off[0].flagged);
    assert_eq!(
        direct_off[0].decision_source,
        FilterDecisionSource::ModelSafe
    );
}

#[tokio::test]
async fn batch_partial_failure_dedup_fail_open_cache_guard_and_snapshot_verdicts() {
    let nsfw_jpeg = make_tiny_jpeg(240, 20, 180);
    let nsfw_b64 = STANDARD.encode(&nsfw_jpeg);
    let img_available = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let predict_calls = Arc::new(AtomicUsize::new(0));

    let img_flag_route = img_available.clone();
    let predict_calls_route = predict_calls.clone();
    let nsfw_b64_route = nsfw_b64.clone();

    let app = Router::new()
        .route(
            "/predict",
            post(move |Json(req): Json<FilterPredictRequest>| {
                let predict_calls_route = predict_calls_route.clone();
                let nsfw_b64_route = nsfw_b64_route.clone();
                async move {
                    predict_calls_route.fetch_add(1, Ordering::SeqCst);
                    let title = req.title.unwrap_or_default();
                    if title.contains("[SERVER_BOOM]") {
                        return (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Json(json!({"error": "simulated backend failure"})),
                        )
                            .into_response();
                    }
                    let has_nsfw_img = req.images_base64.iter().any(|b| b == &nsfw_b64_route);
                    let p = if has_nsfw_img || title.contains("[FLAG_ME]") {
                        0.91
                    } else {
                        0.04
                    };
                    (
                        StatusCode::OK,
                        Json(FilterProbabilities {
                            prob: p,
                            gore_prob: 0.01,
                            nsfw_prob: p,
                            text_prob: Some(if title.contains("[FLAG_ME]") {
                                0.91
                            } else {
                                0.04
                            }),
                            title_prob: Some(if title.contains("[FLAG_ME]") {
                                0.91
                            } else {
                                0.04
                            }),
                            image_prob: has_nsfw_img.then_some(0.91),
                            per_image_probs: if has_nsfw_img { vec![0.91] } else { vec![] },
                            ..Default::default()
                        }),
                    )
                        .into_response()
                }
            }),
        )
        .route(
            "/flaky-nsfw.jpg",
            get(move || {
                let ready = img_flag_route.load(Ordering::SeqCst);
                let bytes = nsfw_jpeg.clone();
                async move {
                    if !ready {
                        (StatusCode::SERVICE_UNAVAILABLE, Vec::<u8>::new()).into_response()
                    } else {
                        (
                            StatusCode::OK,
                            [(header::CONTENT_TYPE, "image/jpeg")],
                            bytes,
                        )
                            .into_response()
                    }
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_events(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            https_only: true,
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(format!("{base_url}/predict")),
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
        events.clone(),
    );
    engine.set_allow_loopback_image_urls_for_testing(true);

    // 1. Batch with duplicate (target_key, content_sig) + 1 failing item + 1 valid flagged item
    let dup_target = FilterEvaluationTarget {
        target_key: "addon:workshop:3001".into(),
        addon_id: None,
        workshop_id: None,
        title: "Clean Map".into(),
        description: None,
        tags: vec![],
        image_sources: vec![],
        revision_hint: None,
        bypass_cache: false,
    };
    let batch_res = engine
        .evaluate_filter_items(vec![
            dup_target.clone(),
            dup_target.clone(),
            FilterEvaluationTarget {
                target_key: "addon:workshop:3002".into(),
                addon_id: None,
                workshop_id: None,
                title: "[SERVER_BOOM] Broken Item".into(),
                description: None,
                tags: vec![],
                image_sources: vec![],
                revision_hint: None,
                bypass_cache: false,
            },
            FilterEvaluationTarget {
                target_key: "addon:workshop:3003".into(),
                addon_id: None,
                workshop_id: None,
                title: "[FLAG_ME] Adult Mod".into(),
                description: None,
                tags: vec![],
                image_sources: vec![],
                revision_hint: None,
                bypass_cache: false,
            },
        ])
        .await
        .unwrap();

    // 4 items returned in input order: 3001 (Completed), 3001 (Completed), 3002 (Failed), 3003 (Completed)
    assert_eq!(batch_res.items.len(), 4);
    assert_eq!(batch_res.items[0].target_key, "addon:workshop:3001");
    assert_eq!(batch_res.items[1].target_key, "addon:workshop:3001");
    assert_eq!(batch_res.items[2].target_key, "addon:workshop:3002");
    assert_eq!(batch_res.items[3].target_key, "addon:workshop:3003");
    assert!(matches!(
        &batch_res.items[0].outcome,
        FilterTargetOutcome::Completed {
            verdict,
            complete: true
        } if !verdict.flagged && verdict.complete
    ));
    assert!(matches!(
        &batch_res.items[2].outcome,
        FilterTargetOutcome::Failed { error } if error.contains("500")
    ));
    assert!(matches!(
        &batch_res.items[3].outcome,
        FilterTargetOutcome::Completed {
            verdict,
            complete: true
        } if verdict.flagged && verdict.complete
    ));
    // Dedup ensured only 3 backend /predict calls (3001 once, 3002 once, 3003 once), NOT 4!
    assert_eq!(predict_calls.load(Ordering::SeqCst), 3);

    // Verify FilterVerdictsUpdated events stream per completed card with canonical policy_signature matching snapshot
    let snap = engine.snapshot().unwrap();
    assert_eq!(snap.filter_policy_signature, batch_res.policy_signature);
    let drained = events.drain();
    let streamed_keys: Vec<String> = drained
        .iter()
        .filter_map(|ev| match ev {
            CoreEvent::FilterVerdictsUpdated {
                verdicts,
                policy_signature: Some(sig),
                cache_generation,
            } if sig == &snap.filter_policy_signature
                && *cache_generation == snap.filter_cache_generation =>
            {
                Some(
                    verdicts
                        .iter()
                        .map(|v| v.target_key.clone())
                        .collect::<Vec<_>>(),
                )
            }
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(streamed_keys.len(), 2);
    assert!(streamed_keys.contains(&"addon:workshop:3001".to_string()));
    assert!(streamed_keys.contains(&"addon:workshop:3003".to_string()));
    assert!(!streamed_keys.contains(&"addon:workshop:3002".to_string()));

    // Verify snapshot.cached_filter_verdicts is populated immediately at startup / snapshot()!
    assert_eq!(snap.cached_filter_verdicts.len(), 2);

    // 2. Fail-open cache poisoning guard: transient image 503 must return `complete: false`, NOT emit final event, and NOT cache `!flagged`!
    let flaky_url = format!("{base_url}/flaky-nsfw.jpg");
    let first_try = engine
        .evaluate_filter_items(vec![FilterEvaluationTarget {
            target_key: "ws:3099".into(),
            addon_id: None,
            workshop_id: None,
            title: "Innocent Title With NSFW Preview".into(),
            description: None,
            tags: vec![],
            image_sources: vec![flaky_url.clone()],
            revision_hint: None,
            bypass_cache: false,
        }])
        .await
        .unwrap();
    assert_eq!(first_try.items.len(), 1);
    match &first_try.items[0].outcome {
        FilterTargetOutcome::Completed { verdict, complete } => {
            assert!(
                !verdict.flagged,
                "when preview returns 503, text-only score is safe"
            );
            assert!(
                !complete,
                "incomplete safe verdict must report complete == false"
            );
            assert!(!verdict.complete);
        }
        other => panic!("expected Completed(complete=false), got {other:?}"),
    }
    let incomplete_events = events.drain();
    assert!(
        !incomplete_events
            .iter()
            .any(|ev| matches!(ev, CoreEvent::FilterVerdictsUpdated { .. })),
        "incomplete safe evaluation must NOT emit final FilterVerdictsUpdated"
    );

    // Now the image server recovers (200 OK). Re-evaluating with `bypass_cache: false` MUST NOT hit a poisoned safe cache!
    img_available.store(true, Ordering::SeqCst);
    let second_try = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:3099".into(),
                addon_id: None,
                workshop_id: None,
                title: "Innocent Title With NSFW Preview".into(),
                description: None,
                tags: vec![],
                image_sources: vec![flaky_url],
                revision_hint: None,
                bypass_cache: false,
            }])
            .await
            .unwrap(),
    );
    assert!(
        second_try[0].flagged && second_try[0].complete,
        "transient image failure must not poison filter_verdicts with false-safe!"
    );

    // 3. Stale policy_sig pruning: changing threshold via save_config prunes old policy rows immediately
    let mut updated_cfg = engine.config();
    updated_cfg.filter.flag_threshold = 0.65;
    engine.save_config_async(updated_cfg).await.unwrap();
    let _ = engine
        .evaluate_filter_items(vec![dup_target])
        .await
        .unwrap();
    // Total rows across entire `filter_verdicts` table must only belong to the new policy_sig (1 row)!
    assert_eq!(engine.clear_filter_cache().unwrap().count, 1);
}

#[test]
fn local_non_workshop_vpk_in_place_edit_migrates_unbound_and_bound_exclusions() {
    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();

    let unbound_vpk = loading_dir.join("custom_survivor_alpha.vpk");
    let bound_vpk = loading_dir.join("custom_survivor_beta.vpk");

    create_test_vpk(
        &unbound_vpk,
        "Local Alpha Skin",
        "LocalAuthor",
        false,
        None,
        b"alpha-v1-bytes",
    );
    create_test_vpk(
        &bound_vpk,
        "Local Beta Skin",
        "LocalAuthor",
        false,
        None,
        b"beta-v1-bytes",
    );

    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    );

    let snap1 = engine.scan().unwrap();
    assert_eq!(snap1.addons.len(), 2);

    let alpha_v1 = snap1
        .addons
        .iter()
        .find(|a| a.current_file_name.as_deref() == Some("custom_survivor_alpha.vpk"))
        .unwrap()
        .clone();
    let beta_v1 = snap1
        .addons
        .iter()
        .find(|a| a.current_file_name.as_deref() == Some("custom_survivor_beta.vpk"))
        .unwrap()
        .clone();
    assert!(alpha_v1.workshop_id.is_none());
    assert!(alpha_v1.id.as_str().starts_with("hash:"));
    assert!(beta_v1.workshop_id.is_none());
    assert!(beta_v1.id.as_str().starts_with("hash:"));
    let beta_hash_v1 = beta_v1.content_hash.clone().unwrap();

    // Unbound exclusion on alpha_v1
    engine
        .upsert_filter_exclusion(UpsertFilterExclusionRequest {
            addon_id: alpha_v1.id.clone(),
            display_level: ExclusionDisplayLevel::HideImage,
            bind_fingerprint: Some(false),
            note: Some("Unbound local exclusion".into()),
        })
        .unwrap();

    // Fingerprint-bound exclusion on beta_v1
    engine
        .upsert_filter_exclusion(UpsertFilterExclusionRequest {
            addon_id: beta_v1.id.clone(),
            display_level: ExclusionDisplayLevel::BlurImage,
            bind_fingerprint: Some(true),
            note: Some("Bound local exclusion".into()),
        })
        .unwrap();

    // Modify both local VPKs in-place on disk with new payload hashes
    create_test_vpk(
        &unbound_vpk,
        "Local Alpha Skin",
        "LocalAuthor",
        false,
        None,
        b"alpha-v2-modified-payload",
    );
    create_test_vpk(
        &bound_vpk,
        "Local Beta Skin",
        "LocalAuthor",
        false,
        None,
        b"beta-v2-modified-payload",
    );

    let snap2 = engine.scan().unwrap();
    let alpha_v2 = snap2
        .addons
        .iter()
        .find(|a| {
            a.install_state == l4a_protocol::InstallState::Installed
                && a.current_file_name.as_deref() == Some("custom_survivor_alpha.vpk")
        })
        .unwrap();
    let beta_v2 = snap2
        .addons
        .iter()
        .find(|a| {
            a.install_state == l4a_protocol::InstallState::Installed
                && a.current_file_name.as_deref() == Some("custom_survivor_beta.vpk")
        })
        .unwrap();
    assert_ne!(alpha_v1.id, alpha_v2.id);
    assert_ne!(beta_v1.id, beta_v2.id);

    assert_eq!(snap2.filter_exclusions.len(), 2);

    // Unbound exclusion migrated to alpha_v2 and stays valid!
    let excl_alpha = snap2
        .filter_exclusions
        .iter()
        .find(|e| e.addon_id == alpha_v2.id)
        .expect("unbound exclusion must migrate to new hash AddonId");
    assert!(!excl_alpha.bind_fingerprint);
    assert!(excl_alpha.fingerprint_valid);

    // Bound exclusion migrated to beta_v2, preserving bound_fingerprint = beta_hash_v1 and marking fingerprint_valid = false!
    let excl_beta = snap2
        .filter_exclusions
        .iter()
        .find(|e| e.addon_id == beta_v2.id)
        .expect(
            "bound exclusion must migrate to new hash AddonId instead of stranding on dead row",
        );
    assert!(excl_beta.bind_fingerprint);
    assert_eq!(
        excl_beta.bound_fingerprint.as_deref(),
        Some(beta_hash_v1.as_str())
    );
    assert_eq!(excl_beta.current_fingerprint, beta_v2.content_hash);
    assert!(!excl_beta.fingerprint_valid);
}

#[tokio::test]
async fn ssrf_loopback_blocked_by_default_and_max_images_clamped_on_toml_load() {
    // 1. Verify settings.toml clamps maxImages and ignores removed legacy preset/localParams fields
    let dir = tempdir().unwrap();
    let settings_path = dir.path().join("settings.toml");
    std::fs::write(
        &settings_path,
        r#"
loadingDir = ""
workshopDir = ""

[filter]
enabled = true
localCommand = "python l4filter.py --stdio"
maxImages = 99
preset = "strict"
"#,
    )
    .unwrap();
    let loaded = l4a_core::load_config(&settings_path).unwrap();
    assert!(loaded.filter.enabled);
    assert_eq!(loaded.filter.max_images, 8);

    // 2. Verify loopback image URLs are NOT fetched in production mode (default allow_loopback = false)
    let loopback_img_hits = Arc::new(AtomicUsize::new(0));
    let hits_ref = loopback_img_hits.clone();
    let jpeg = make_tiny_jpeg(250, 10, 10);

    let app = Router::new()
        .route(
            "/secret-internal.jpg",
            get(move || {
                let hits_ref = hits_ref.clone();
                let bytes = jpeg.clone();
                async move {
                    hits_ref.fetch_add(1, Ordering::SeqCst);
                    (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "image/jpeg")],
                        bytes,
                    )
                        .into_response()
                }
            }),
        )
        .route(
            "/predict",
            post(|Json(req): Json<RawFilterPredictRequest>| async move {
                assert!(
                    req.images_base64.is_empty() && req.image_base64.is_none(),
                    "blocked SSRF URL must never be forwarded or uploaded"
                );
                Json(FilterProbabilities {
                    prob: 0.05,
                    gore_prob: 0.01,
                    nsfw_prob: 0.04,
                    ..Default::default()
                })
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();
    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            https_only: true,
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(format!("{base_url}/predict")),
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    );
    // Intentionally do NOT call set_allow_loopback_image_urls_for_testing(true)!
    let _ = engine
        .evaluate_filter_items(vec![FilterEvaluationTarget {
            target_key: "ws:8888".into(),
            addon_id: None,
            workshop_id: None,
            title: "SSRF Probe Addon".into(),
            description: None,
            tags: vec![],
            image_sources: vec![
                format!("{base_url}/secret-internal.jpg"),
                "http://169.254.169.254/latest/meta-data/".into(),
                "https://evil.example.com/track.jpg".into(),
            ],
            revision_hint: None,
            bypass_cache: true,
        }])
        .await
        .unwrap();

    assert_eq!(
        loopback_img_hits.load(Ordering::SeqCst),
        0,
        "production mode must never fetch loopback image URLs without explicit testing flag"
    );
}

#[tokio::test]
async fn raw_predict_snake_case_wire_format_in_local_and_custom_endpoint_modes() {
    let safe_jpeg = make_tiny_jpeg(10, 200, 10);
    let nsfw_jpeg = make_tiny_jpeg(245, 12, 195);
    let nsfw_b64 = STANDARD.encode(&nsfw_jpeg);
    let safe_data_url = format!("data:image/jpeg;base64,{}", STANDARD.encode(&safe_jpeg));
    let nsfw_data_url = format!("data:image/jpeg;base64,{nsfw_b64}");

    // 1. CustomEndpoint mode against a strict stock Left4Filters `/predict` mock that REJECTS
    //    `imagesBase64` / `imageBase64` with HTTP 400 and requires `images_base64`!
    let strict_nsfw_b64 = nsfw_b64.clone();
    let saw_snake_images = Arc::new(AtomicUsize::new(0));
    let saw_ref = saw_snake_images.clone();
    let strict_app = Router::new().route(
        "/predict",
        post(move |Json(raw): Json<Value>| {
            let strict_nsfw_b64 = strict_nsfw_b64.clone();
            let saw_ref = saw_ref.clone();
            async move {
                if raw.get("imagesBase64").is_some()
                    || raw.get("imageBase64").is_some()
                    || raw.get("imageUrls").is_some()
                {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({"error": "camelCase image keys rejected by raw /predict"})),
                    )
                        .into_response();
                }
                let imgs = raw
                    .get("images_base64")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if !imgs.is_empty() {
                    saw_ref.fetch_add(1, Ordering::SeqCst);
                }
                let is_nsfw = imgs
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|s| s == strict_nsfw_b64);
                let p = if is_nsfw { 0.91 } else { 0.02 };
                (
                    StatusCode::OK,
                    Json(json!({
                        "prob": p,
                        "gore_prob": 0.01,
                        "nsfw_prob": p,
                    })),
                )
                    .into_response()
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, strict_app).await.unwrap();
    });

    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();

    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            https_only: false,
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(format!("http://{addr}")),
                subdivide_modalities: true,
                modality_threshold: 0.30,
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    );

    let custom_verdicts = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:9100".into(),
                addon_id: None,
                workshop_id: None,
                title: "Clean Title".into(),
                description: Some("Clean desc".into()),
                tags: vec!["Skin".into()],
                image_sources: vec![safe_data_url.clone(), nsfw_data_url.clone()],
                revision_hint: Some("rev-custom".into()),
                bypass_cache: false,
            }])
            .await
            .unwrap(),
    );
    assert!(custom_verdicts[0].flagged);
    assert_eq!(custom_verdicts[0].evaluated_image_indices, vec![0, 1]);
    assert_eq!(custom_verdicts[0].sensitive_image_indices, vec![1]);
    // Joint + 2 per-image unimodal calls all carried `images_base64`
    assert!(saw_snake_images.load(Ordering::SeqCst) >= 3);

    // 2. Local mode: spawn a strict Python JSONL stdio worker that errors if `imagesBase64` /
    //    `imageBase64` is sent, requires `images_base64`, and verifies slot 1 identification.
    let py = python_executable();
    let worker_py = dir.path().join("strict_snake_stdio.py");
    let py_script = format!(
        r#"import json, sys
NSFW_B64 = "{nsfw_b64}"
print(json.dumps({{"event": "ready", "model": "MockSnakeModel", "version": "1.0.0", "vision_provider": "CPUExecutionProvider"}}), flush=True)
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    req = json.loads(line)
    req_id = req.get("id")
    op = req.get("op", "predict")
    if op == "health":
        print(json.dumps({{"id": req_id, "status": "ok"}}), flush=True)
        continue
    if op == "shutdown":
        print(json.dumps({{"id": req_id, "status": "shutting_down"}}), flush=True)
        break
    if "imagesBase64" in req or "imageBase64" in req:
        print(json.dumps({{"id": req_id, "error": "camelCase image field rejected"}}), flush=True)
        continue
    imgs = req.get("images_base64") or []
    p = 0.93 if NSFW_B64 in imgs else 0.02
    print(json.dumps({{"id": req_id, "prob": p, "gore_prob": 0.01, "nsfw_prob": p}}), flush=True)
"#
    );
    std::fs::write(&worker_py, py_script).unwrap();

    let mut local_cfg = engine.config();
    local_cfg.filter.mode = ClientFilterSourceMode::Local;
    local_cfg.filter.local_command = format!("\"{py}\" \"{}\"", worker_py.display());
    local_cfg.filter.max_images = 4;
    engine.save_config_async(local_cfg).await.unwrap();

    engine.start_local_filter_service().await.unwrap();
    let local_verdicts = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:9101".into(),
                addon_id: None,
                workshop_id: None,
                title: "Clean Local Addon".into(),
                description: Some("Clean local desc".into()),
                tags: vec!["Skin".into()],
                image_sources: vec![safe_data_url, nsfw_data_url],
                revision_hint: Some("rev-local".into()),
                bypass_cache: false,
            }])
            .await
            .unwrap(),
    );
    assert!(local_verdicts[0].flagged);
    assert_eq!(local_verdicts[0].evaluated_image_indices, vec![0, 1]);
    assert_eq!(local_verdicts[0].sensitive_image_indices, vec![1]);

    engine.shutdown().await;
}

#[tokio::test]
async fn in_place_addon_vpk_rescan_invalidates_snapshot_cached_filter_verdict() {
    let app = Router::new().route(
        "/predict",
        post(|Json(req): Json<RawFilterPredictRequest>| async move {
            let title = req.title.unwrap_or_default();
            let p = if title.contains("Explicit V2") {
                0.94
            } else {
                0.03
            };
            Json(FilterProbabilities {
                prob: p,
                gore_prob: 0.01,
                nsfw_prob: p,
                text_prob: Some(p),
                title_prob: Some(p),
                ..Default::default()
            })
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();
    let vpk_path = loading_dir.join("777888.vpk");
    create_test_vpk(
        &vpk_path,
        "Safe V1 Survivor",
        "Mapper",
        false,
        None,
        b"v1-safe-bytes",
    );

    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            https_only: false,
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(format!("http://{addr}/predict")),
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    );

    let snap1 = engine.scan().unwrap();
    assert_eq!(snap1.addons.len(), 1);
    let addon_v1 = &snap1.addons[0];
    assert_eq!(addon_v1.id.as_str(), "ws:777888");

    let target_v1 = l4a_core::filter::build_addon_filter_target(addon_v1);
    let expected_rev_v1 = target_v1.revision_hint.clone();
    let batch1 = engine.evaluate_filter_items(vec![target_v1]).await.unwrap();
    let verdicts1 = unwrap_verdicts(batch1);
    assert!(!verdicts1[0].flagged);
    assert_eq!(verdicts1[0].revision_hint, expected_rev_v1);

    let snap_cached = engine.snapshot().unwrap();
    assert_eq!(snap_cached.cached_filter_verdicts.len(), 1);
    assert_eq!(
        snap_cached.cached_filter_verdicts[0].revision_hint,
        expected_rev_v1
    );

    // Modify 777888.vpk in-place on disk (same AddonId `ws:777888`, new content/title)
    create_test_vpk(
        &vpk_path,
        "Explicit V2 Survivor",
        "Mapper",
        false,
        None,
        b"v2-modified-nsfw-bytes-longer",
    );
    let snap2 = engine.scan().unwrap();
    assert_eq!(snap2.addons.len(), 1);
    assert_eq!(snap2.addons[0].id.as_str(), "ws:777888");
    assert!(
        snap2.cached_filter_verdicts.is_empty(),
        "in-place VPK update must immediately drop stale cached verdict from snapshot"
    );

    let target_v2 = l4a_core::filter::build_addon_filter_target(&snap2.addons[0]);
    let verdicts2 = unwrap_verdicts(engine.evaluate_filter_items(vec![target_v2]).await.unwrap());
    assert!(verdicts2[0].flagged);
    assert_eq!(engine.snapshot().unwrap().cached_filter_verdicts.len(), 1);
}

#[tokio::test]
async fn gallery_slot_mapping_with_404_gap_incomplete_safe_and_failed_outcomes() {
    let safe_jpeg = make_tiny_jpeg(20, 210, 30);
    let nsfw_jpeg = make_tiny_jpeg(250, 15, 200);
    let nsfw_b64 = STANDARD.encode(&nsfw_jpeg);
    let nsfw_b64_pred = nsfw_b64.clone();

    let app = Router::new()
        .route(
            "/predict",
            post(move |Json(req): Json<RawFilterPredictRequest>| {
                let nsfw_b64_pred = nsfw_b64_pred.clone();
                async move {
                    if req.title.as_deref().unwrap_or("").contains("[HARD_FAIL]") {
                        return (
                            StatusCode::BAD_GATEWAY,
                            Json(json!({"error": "upstream down"})),
                        )
                            .into_response();
                    }
                    let per_img: Vec<f32> = req
                        .images_base64
                        .iter()
                        .map(|b| if b == &nsfw_b64_pred { 0.94 } else { 0.02 })
                        .collect();
                    let max_img = per_img.iter().copied().fold(0.0_f32, f32::max);
                    (
                        StatusCode::OK,
                        Json(FilterProbabilities {
                            prob: max_img.max(0.02),
                            gore_prob: 0.01,
                            nsfw_prob: max_img.max(0.02),
                            text_prob: Some(0.02),
                            title_prob: Some(0.02),
                            image_prob: (!per_img.is_empty()).then_some(max_img),
                            per_image_probs: per_img,
                            ..Default::default()
                        }),
                    )
                        .into_response()
                }
            }),
        )
        .route(
            "/img/missing_0.jpg",
            get(|| async { (StatusCode::NOT_FOUND, Vec::<u8>::new()).into_response() }),
        )
        .route(
            "/img/safe_1.jpg",
            get(move || {
                let bytes = safe_jpeg.clone();
                async move {
                    (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "image/jpeg")],
                        bytes,
                    )
                        .into_response()
                }
            }),
        )
        .route(
            "/img/nsfw_2.jpg",
            get(move || {
                let bytes = nsfw_jpeg.clone();
                async move {
                    (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "image/jpeg")],
                        bytes,
                    )
                        .into_response()
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();
    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            https_only: false,
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(format!("{base_url}/predict")),
                subdivide_modalities: true,
                modality_threshold: 0.30,
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    );
    engine.set_allow_loopback_image_urls_for_testing(true);

    let url_0_404 = format!("{base_url}/img/missing_0.jpg");
    let url_1_safe = format!("{base_url}/img/safe_1.jpg");
    let url_2_nsfw = format!("{base_url}/img/nsfw_2.jpg");

    let batch = engine
        .evaluate_filter_items(vec![
            // Item A: slot 0 404s, slot 1 safe, slot 2 NSFW -> evaluated=[1, 2], sensitive=[2], complete=true
            FilterEvaluationTarget {
                target_key: "ws:slot-flagged".into(),
                addon_id: None,
                workshop_id: None,
                title: "Gallery With Missing Cover".into(),
                description: None,
                tags: vec![],
                image_sources: vec![url_0_404.clone(), url_1_safe.clone(), url_2_nsfw],
                revision_hint: Some("r1".into()),
                bypass_cache: false,
            },
            // Item B: slot 0 404s, slot 1 safe -> unflagged with load error -> complete=false!
            FilterEvaluationTarget {
                target_key: "ws:slot-incomplete-safe".into(),
                addon_id: None,
                workshop_id: None,
                title: "Safe Item With Missing Gallery Slot".into(),
                description: None,
                tags: vec![],
                image_sources: vec![url_0_404, url_1_safe],
                revision_hint: Some("r1".into()),
                bypass_cache: false,
            },
            // Item C: backend 502 -> FilterTargetOutcome::Failed
            FilterEvaluationTarget {
                target_key: "ws:slot-failed".into(),
                addon_id: None,
                workshop_id: None,
                title: "[HARD_FAIL] Broken Upstream".into(),
                description: None,
                tags: vec![],
                image_sources: vec![],
                revision_hint: Some("r1".into()),
                bypass_cache: false,
            },
        ])
        .await
        .unwrap();

    assert_eq!(batch.items.len(), 3);

    match &batch.items[0].outcome {
        FilterTargetOutcome::Completed { verdict, complete } => {
            assert!(verdict.flagged);
            assert!(!*complete && !verdict.complete);
            assert_eq!(verdict.evaluated_image_indices, vec![1, 2]);
            assert_eq!(verdict.sensitive_image_indices, vec![2]);
        }
        other => panic!("expected Completed for item 0, got {other:?}"),
    }

    match &batch.items[1].outcome {
        FilterTargetOutcome::Completed { verdict, complete } => {
            assert!(!verdict.flagged);
            assert!(!*complete && !verdict.complete);
            assert_eq!(verdict.evaluated_image_indices, vec![1]);
            assert!(verdict.sensitive_image_indices.is_empty());
        }
        other => panic!("expected Completed(complete=false) for item 1, got {other:?}"),
    }

    assert!(matches!(
        &batch.items[2].outcome,
        FilterTargetOutcome::Failed { error } if error.contains("502")
    ));

    assert!(engine.snapshot().unwrap().cached_filter_verdicts.is_empty());
}

#[tokio::test]
async fn mixed_local_and_remote_images_preserve_exact_gallery_slot_order() {
    let safe_jpeg = make_tiny_jpeg(25, 200, 25);
    let nsfw_jpeg = make_tiny_jpeg(245, 25, 210);
    let nsfw_b64 = STANDARD.encode(&nsfw_jpeg);
    let nsfw_data_url = format!("data:image/jpeg;base64,{nsfw_b64}");

    let nsfw_b64_pred = nsfw_b64.clone();
    let app = Router::new()
        .route(
            "/api/v1/filter/predict",
            post(move |Json(req): Json<FilterPredictRequest>| {
                let nsfw_b64_pred = nsfw_b64_pred.clone();
                async move {
                    assert!(
                        req.image_urls.is_empty(),
                        "mixed remote + inline sources must send all images in slot order via images_base64"
                    );
                    let per_img: Vec<f32> = req
                        .images_base64
                        .iter()
                        .map(|b| if b == &nsfw_b64_pred { 0.93 } else { 0.02 })
                        .collect();
                    Json(FilterProbabilities {
                        prob: 0.93,
                        gore_prob: 0.01,
                        nsfw_prob: 0.93,
                        text_prob: Some(0.02),
                        title_prob: Some(0.02),
                        image_prob: Some(0.93),
                        per_image_probs: per_img,
                        ..Default::default()
                    })
                }
            }),
        )
        .route(
            "/remote-safe-slot0.jpg",
            get(move || {
                let bytes = safe_jpeg.clone();
                async move {
                    (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "image/jpeg")],
                        bytes,
                    )
                        .into_response()
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();
    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            https_only: false,
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(base_url.clone()),
                subdivide_modalities: true,
                modality_threshold: 0.30,
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    );
    engine.set_allow_loopback_image_urls_for_testing(true);

    // Slot 0 is a remote URL (safe), Slot 1 is a data URL (NSFW).
    let verdicts = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:mixed-gallery-slots".into(),
                addon_id: None,
                workshop_id: None,
                title: "Mixed Gallery Item".into(),
                description: None,
                tags: vec![],
                image_sources: vec![format!("{base_url}/remote-safe-slot0.jpg"), nsfw_data_url],
                revision_hint: None,
                bypass_cache: false,
            }])
            .await
            .unwrap(),
    );
    assert_eq!(verdicts[0].evaluated_image_indices, vec![0, 1]);
    assert_eq!(
        verdicts[0].sensitive_image_indices,
        vec![1],
        "slot 1 (inline NSFW) must not shift ahead of slot 0 (remote safe)"
    );
}

#[tokio::test]
async fn remote_endpoint_verdicts_expire_after_max_age_ttl() {
    let predict_hits = Arc::new(AtomicUsize::new(0));
    let hits_pred = predict_hits.clone();

    let app = Router::new().route(
        "/api/v1/filter/predict",
        post(move |Json(_req): Json<FilterPredictRequest>| {
            let hits_pred = hits_pred.clone();
            async move {
                hits_pred.fetch_add(1, Ordering::SeqCst);
                Json(FilterProbabilities {
                    prob: 0.91,
                    gore_prob: 0.01,
                    nsfw_prob: 0.91,
                    text_prob: Some(0.91),
                    title_prob: Some(0.91),
                    ..Default::default()
                })
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();
    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            https_only: false,
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(base_url),
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    );

    let target = FilterEvaluationTarget {
        target_key: "ws:remote-ttl-1".into(),
        addon_id: None,
        workshop_id: None,
        title: "Mod Sensitive Under Remote Endpoint".into(),
        description: None,
        tags: vec![],
        image_sources: vec![],
        revision_hint: Some("v1".into()),
        bypass_cache: false,
    };

    let batch = engine
        .evaluate_filter_items(vec![target.clone()])
        .await
        .unwrap();
    let sig = batch.policy_signature.clone();
    let verdicts = unwrap_verdicts(batch);
    assert!(verdicts[0].flagged);
    assert_eq!(predict_hits.load(Ordering::SeqCst), 1);
    assert_eq!(engine.snapshot().unwrap().cached_filter_verdicts.len(), 1);

    // Verify 1-hour max-age expiry on remote verdicts even when policy_sig is unchanged
    let mut aged = verdicts[0].clone();
    aged.evaluated_at = chrono::Utc::now() - chrono::TimeDelta::minutes(61);
    let content_sig = l4a_core::filter::evaluator::compute_content_signature(&target, 4);
    engine
        .db()
        .put_cached_filter_verdict(&target.target_key, &content_sig, None, &sig, &sig, &aged)
        .unwrap();
    assert!(
        engine.snapshot().unwrap().cached_filter_verdicts.is_empty(),
        "remote verdict older than 1 hour must expire from snapshot"
    );
    let _ = engine.evaluate_filter_items(vec![target]).await.unwrap();
    assert_eq!(
        predict_hits.load(Ordering::SeqCst),
        2,
        "expired >1h remote verdict must trigger fresh backend evaluation"
    );
}

#[tokio::test]
async fn late_finishing_old_policy_evaluation_never_prunes_active_policy_cache() {
    let slow_entered = Arc::new(tokio::sync::Notify::new());
    let slow_release = Arc::new(tokio::sync::Notify::new());

    let entered_route = slow_entered.clone();
    let release_route = slow_release.clone();

    let app = Router::new().route(
        "/predict",
        post(move |Json(req): Json<RawFilterPredictRequest>| {
            let entered_route = entered_route.clone();
            let release_route = release_route.clone();
            async move {
                let title = req.title.unwrap_or_default();
                if title.contains("[SLOW_OLD_POLICY]") {
                    entered_route.notify_one();
                    release_route.notified().await;
                }
                Json(FilterProbabilities {
                    prob: 0.80,
                    gore_prob: 0.01,
                    nsfw_prob: 0.80,
                    text_prob: Some(0.80),
                    title_prob: Some(0.80),
                    ..Default::default()
                })
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();
    let engine = Arc::new(make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            https_only: false,
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(format!("http://{addr}/predict")),
                flag_threshold: 0.72,
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    ));

    let engine_slow = engine.clone();
    let slow_task = tokio::spawn(async move {
        engine_slow
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:slow-old".into(),
                addon_id: None,
                workshop_id: None,
                title: "[SLOW_OLD_POLICY] In-Flight Item".into(),
                description: None,
                tags: vec![],
                image_sources: vec![],
                revision_hint: None,
                bypass_cache: false,
            }])
            .await
            .unwrap()
    });

    slow_entered.notified().await;

    // Switch active policy while `ws:slow-old` is in flight, and populate active policy's cache!
    let mut next_cfg = engine.config();
    next_cfg.filter.flag_threshold = 0.55;
    engine.save_config_async(next_cfg).await.unwrap();

    let fast_batch = engine
        .evaluate_filter_items(vec![FilterEvaluationTarget {
            target_key: "ws:fast-new".into(),
            addon_id: None,
            workshop_id: None,
            title: "Active Policy Item".into(),
            description: None,
            tags: vec![],
            image_sources: vec![],
            revision_hint: None,
            bypass_cache: false,
        }])
        .await
        .unwrap();
    let active_sig = fast_batch.policy_signature.clone();
    assert_eq!(engine.snapshot().unwrap().cached_filter_verdicts.len(), 1);

    // Now allow the old-policy evaluation to finish late
    slow_release.notify_one();
    let slow_batch = slow_task.await.unwrap();
    assert_ne!(slow_batch.policy_signature, active_sig);

    // Active policy's cached verdict MUST remain intact, and old-policy verdict MUST NOT be persisted!
    let snap = engine.snapshot().unwrap();
    assert_eq!(snap.filter_policy_signature, active_sig);
    assert_eq!(snap.cached_filter_verdicts.len(), 1);
    assert_eq!(snap.cached_filter_verdicts[0].target_key, "ws:fast-new");
    let engine_slow = engine.clone();
    let slow_task = tokio::spawn(async move {
        engine_slow
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:before-clear".into(),
                addon_id: None,
                workshop_id: None,
                title: "[SLOW_OLD_POLICY] Waiting during cache clear".into(),
                description: None,
                tags: vec![],
                image_sources: vec![],
                revision_hint: None,
                bypass_cache: false,
            }])
            .await
            .unwrap()
    });
    slow_entered.notified().await;
    let cleared = engine.clear_filter_cache().unwrap();
    assert_eq!(cleared.count, 1);
    slow_release.notify_one();
    let stale = slow_task.await.unwrap();
    assert_eq!(stale.policy_signature, active_sig);
    assert!(stale.cache_generation < cleared.cache_generation);
    assert!(matches!(
        stale.items[0].outcome,
        FilterTargetOutcome::Failed { .. }
    ));
    assert!(engine.snapshot().unwrap().cached_filter_verdicts.is_empty());
}

#[tokio::test]
async fn malformed_unicode_data_urls_do_not_panic_and_concurrent_ipc_batches_are_bounded() {
    let in_flight = Arc::new(AtomicUsize::new(0));
    let peak_in_flight = Arc::new(AtomicUsize::new(0));

    let in_flight_ref = in_flight.clone();
    let peak_ref = peak_in_flight.clone();

    let app = Router::new().route(
        "/predict",
        post(move |Json(_req): Json<RawFilterPredictRequest>| {
            let in_flight_ref = in_flight_ref.clone();
            let peak_ref = peak_ref.clone();
            async move {
                let cur = in_flight_ref.fetch_add(1, Ordering::SeqCst) + 1;
                peak_ref.fetch_max(cur, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(35)).await;
                in_flight_ref.fetch_sub(1, Ordering::SeqCst);
                Json(FilterProbabilities {
                    prob: 0.04,
                    gore_prob: 0.01,
                    nsfw_prob: 0.03,
                    text_prob: Some(0.04),
                    title_prob: Some(0.04),
                    ..Default::default()
                })
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();
    let engine = Arc::new(make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            https_only: false,
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(format!("http://{addr}/predict")),
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    ));

    // 1. Malformed multibyte UTF-8 `data:` image inputs must never panic
    let unicode_batch = engine
        .evaluate_filter_items(vec![FilterEvaluationTarget {
            target_key: "ws:unicode-malformed".into(),
            addon_id: None,
            workshop_id: None,
            title: "Unicode Malformed Data URL Test".into(),
            description: None,
            tags: vec![],
            image_sources: vec![
                "data:中文;base64,AAA".into(),
                "data:image/中文;base64,AAA".into(),
                "中文".into(),
            ],
            revision_hint: None,
            bypass_cache: true,
        }])
        .await
        .unwrap();
    assert_eq!(unicode_batch.items.len(), 1);
    match &unicode_batch.items[0].outcome {
        FilterTargetOutcome::Completed { verdict, complete } => {
            assert!(!verdict.flagged);
            assert!(!*complete && !verdict.complete);
        }
        other => panic!("expected Completed(complete=false), got {other:?}"),
    }

    // 2. Spawn 3 concurrent IPC batches of 4 uncached items (12 items total) and verify global
    //    `filter_eval_semaphore` bounds concurrent backend evaluations to <= 4!
    let mut handles = Vec::new();
    for batch_idx in 0..3 {
        let eng = engine.clone();
        handles.push(tokio::spawn(async move {
            let targets: Vec<FilterEvaluationTarget> = (0..4)
                .map(|i| FilterEvaluationTarget {
                    target_key: format!("ws:conc-{batch_idx}-{i}"),
                    addon_id: None,
                    workshop_id: None,
                    title: format!("Concurrent Item {batch_idx}-{i}"),
                    description: None,
                    tags: vec![],
                    image_sources: vec![],
                    revision_hint: None,
                    bypass_cache: false,
                })
                .collect();
            eng.evaluate_filter_items(targets).await.unwrap()
        }));
    }
    for h in handles {
        let res = h.await.unwrap();
        assert_eq!(res.items.len(), 4);
    }
    let observed_peak = peak_in_flight.load(Ordering::SeqCst);
    assert!(
        observed_peak <= 4,
        "expected global filter_eval_semaphore to bound concurrent /predict calls to <= 4, got {observed_peak}"
    );
}

#[tokio::test]
async fn ws_target_with_addon_id_caches_cleanly_and_startup_failure_enters_error_cooldown() {
    let dir = tempdir().unwrap();
    let loading = dir.path().join("loading");
    std::fs::create_dir_all(&loading).unwrap();

    let vpk_path = loading.join("safe_campaign.vpk");
    create_test_vpk(
        &vpk_path,
        "Safe Campaign",
        "Mapper",
        false,
        None,
        b"safe-campaign-payload",
    );

    let predict_calls = Arc::new(AtomicUsize::new(0));
    let predict_calls_srv = predict_calls.clone();
    let app = Router::new().route(
        "/predict",
        post(move || {
            let calls = predict_calls_srv.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                axum::Json(serde_json::json!({
                    "prob": 0.12,
                    "gore_prob": 0.05,
                    "nsfw_prob": 0.10
                }))
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading.to_string_lossy().into_owned(),
            https_only: false,
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(format!("http://{addr}/predict")),
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    );
    let snap = engine.scan().unwrap();
    let addon = snap.addons.first().expect("scanned addon").clone();

    // 1. A `ws:` target carrying both `addon_id` and a `https://` URL in `revision_hint` (4+ colons)
    //    must NOT be misclassified as a stale local addon and must hit cache on repeat evaluation.
    let ws_target = FilterEvaluationTarget {
        target_key: "ws:123456".into(),
        addon_id: Some(addon.id.clone()),
        workshop_id: Some(l4a_protocol::WorkshopId(123456)),
        title: "Workshop Mirror Item".into(),
        description: Some("Clean description".into()),
        tags: vec!["Campaign".into()],
        image_sources: vec![],
        revision_hint: Some(
            "1763900000:Workshop Mirror Item:imgs=1:https://images.steamusercontent.com/ugc/1/a.jpg"
                .into(),
        ),
        bypass_cache: false,
    };
    let first = engine
        .evaluate_filter_items(vec![ws_target.clone()])
        .await
        .unwrap();
    assert_eq!(first.items.len(), 1);
    assert_eq!(predict_calls.load(Ordering::SeqCst), 1);

    let second = engine.evaluate_filter_items(vec![ws_target]).await.unwrap();
    assert_eq!(second.items.len(), 1);
    assert_eq!(
        predict_calls.load(Ordering::SeqCst),
        1,
        "ws: target with addon_id and URL revision_hint must hit SQLite cache"
    );

    // 2. When auto-start fails after emitting `Starting`, `service_state` must transition to `Error`
    //    (never stuck in `Starting`) and enforce the 3s restart cooldown on immediate retries.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let failing_cmd = dir.path().join("failing_filter.sh");
        std::fs::write(&failing_cmd, "#!/usr/bin/env sh\necho 'boom' >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&failing_cmd, std::fs::Permissions::from_mode(0o700)).unwrap();

        let mut local_cfg = engine.config();
        local_cfg.filter.mode = ClientFilterSourceMode::Local;
        local_cfg.filter.local_command = format!("\"{}\"", failing_cmd.display());
        local_cfg.filter.auto_start_local_service = true;
        engine.save_config_async(local_cfg).await.unwrap();

        let local_target = FilterEvaluationTarget {
            target_key: "ws:auto-start-fail".into(),
            addon_id: None,
            workshop_id: None,
            title: "Auto Start Failure Probe".into(),
            description: None,
            tags: vec![],
            image_sources: vec![],
            revision_hint: None,
            bypass_cache: true,
        };
        let batch1 = engine
            .evaluate_filter_items(vec![local_target.clone()])
            .await
            .unwrap();
        match &batch1.items[0].outcome {
            FilterTargetOutcome::Failed { error } => {
                assert!(
                    error.contains("boom"),
                    "expected failing worker stderr 'boom', got: {error}"
                );
            }
            other => panic!("expected Failed outcome on broken worker boot, got {other:?}"),
        }
        let status = engine.get_local_filter_status().await.unwrap();
        assert_eq!(
            status.service_state,
            LocalFilterServiceState::Error,
            "failed auto-start must transition service_state out of Starting into Error"
        );

        let batch2 = engine
            .evaluate_filter_items(vec![local_target])
            .await
            .unwrap();
        match &batch2.items[0].outcome {
            FilterTargetOutcome::Failed { error } => {
                assert!(
                    error.contains("冷却"),
                    "immediate retry after startup failure must hit 3s cooldown, got: {error}"
                );
            }
            other => panic!("expected cooldown Failed outcome, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn custom_endpoint_image_disabled_does_not_fabricate_zero_image_scores() {
    use axum::{routing::post, Json, Router};
    use serde_json::json;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    let image_only_probes = Arc::new(AtomicUsize::new(0));
    let image_only_probes_srv = image_only_probes.clone();

    let app = Router::new().route(
        "/api/v1/filter/predict",
        post(move |Json(body): Json<serde_json::Value>| {
            let image_only_probes_srv = image_only_probes_srv.clone();
            async move {
                let has_title = body
                    .get("title")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| !s.trim().is_empty());
                if !has_title {
                    image_only_probes_srv.fetch_add(1, Ordering::SeqCst);
                    return Json(json!({
                        "prob": 0.0,
                        "goreProb": 0.0,
                        "nsfwProb": 0.0
                    }));
                }
                // Simulates an endpoint with `enable_image = false`:
                // returns textProb/titleProb, omits imageProb/perImageProbs.
                Json(json!({
                    "prob": 0.91,
                    "goreProb": 0.10,
                    "nsfwProb": 0.91,
                    "textProb": 0.91,
                    "titleProb": 0.91
                }))
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let dir = tempdir().unwrap();
    let loading_dir = dir.path().join("addons");
    std::fs::create_dir_all(&loading_dir).unwrap();
    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading_dir.to_str().unwrap().into(),
            https_only: false,
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(format!("http://{addr}/api/v1/filter/predict")),
                enable_direct_flag: true,
                flag_threshold: 0.72,
                subdivide_modalities: true,
                modality_threshold: 0.30,
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    );

    let png_data_url = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X2dIAAAAASUVORK5CYII=";
    let verdicts = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:custom-img-disabled".into(),
                addon_id: None,
                workshop_id: None,
                title: "Sensitive Custom Endpoint Title".into(),
                description: None,
                tags: vec![],
                image_sources: vec![png_data_url.into()],
                revision_hint: None,
                bypass_cache: true,
            }])
            .await
            .unwrap(),
    );
    assert_eq!(verdicts.len(), 1);
    let verdict = &verdicts[0];
    assert_eq!(
        image_only_probes.load(Ordering::SeqCst),
        0,
        "must not run image-only probes when server returned textProb without imageProb"
    );
    assert!(verdict.flagged);
    assert_eq!(
        verdict.decision_source,
        FilterDecisionSource::ModelDirectFlag
    );
    assert!(
        verdict.probabilities.image_prob.is_none()
            && verdict.probabilities.per_image_probs.is_empty(),
        "image probabilities must remain absent rather than fabricated 0.0"
    );
    assert!(verdict.text_sensitive);
    assert!(!verdict.image_sensitive);
    assert!(verdict.evaluated_image_indices.is_empty());

    server_handle.abort();
}

#[tokio::test]
async fn streaming_evaluation_emits_fast_and_cached_cards_without_waiting_for_slow_cards() {
    let slow_started = Arc::new(tokio::sync::Notify::new());
    let slow_release = Arc::new(tokio::sync::Notify::new());
    let slow_started_srv = slow_started.clone();
    let slow_release_srv = slow_release.clone();

    let app = Router::new().route(
        "/api/v1/filter/predict",
        post(move |Json(req): Json<FilterPredictRequest>| {
            let started = slow_started_srv.clone();
            let release = slow_release_srv.clone();
            async move {
                let title = req.title.unwrap_or_default();
                if title.contains("[SLOW_BLOCKER]") {
                    started.notify_one();
                    release.notified().await;
                }
                let is_flagged = title.contains("[FLAG]");
                Json(FilterProbabilities {
                    prob: if is_flagged { 0.91 } else { 0.04 },
                    gore_prob: 0.01,
                    nsfw_prob: if is_flagged { 0.91 } else { 0.04 },
                    text_prob: Some(if is_flagged { 0.91 } else { 0.04 }),
                    title_prob: Some(if is_flagged { 0.91 } else { 0.04 }),
                    ..Default::default()
                })
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = tempdir().unwrap();
    let loading = dir.path().join("loading");
    std::fs::create_dir_all(&loading).unwrap();

    struct ChannelEventSink {
        tx: tokio::sync::mpsc::UnboundedSender<CoreEvent>,
    }

    impl EventSink for ChannelEventSink {
        fn emit(&self, event: CoreEvent) {
            let _ = self.tx.send(event);
        }
    }

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let sink = Arc::new(ChannelEventSink { tx });
    let engine = Arc::new(make_engine_with_events(
        dir.path(),
        AppConfig {
            loading_dir: loading.to_string_lossy().into_owned(),
            https_only: false,
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(format!("http://{addr}/api/v1/filter/predict")),
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
        sink,
    ));

    let make_target = |key: &str, title: &str| FilterEvaluationTarget {
        target_key: key.into(),
        addon_id: None,
        workshop_id: None,
        title: title.into(),
        description: None,
        tags: vec![],
        image_sources: vec![],
        revision_hint: Some("rev-1".into()),
        bypass_cache: false,
    };

    // Prime one cached verdict so the mixed batch contains both a cache hit and uncached items.
    let cached_target = make_target("ws:cached-0", "Cached Fast Card");
    let _ = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![cached_target.clone()])
            .await
            .unwrap(),
    );
    while rx.try_recv().is_ok() {}

    // Put the slow blocker at index 0 followed by 5 fast uncached cards (> EVAL_CONCURRENCY=4)
    // and 1 cached card to prove both immediate emission and zero head-of-line blocking.
    let batch_targets = vec![
        make_target("ws:slow-0", "[SLOW_BLOCKER] Slow Card"),
        make_target("ws:fast-1", "Fast Safe 1"),
        make_target("ws:fast-2", "[FLAG] Fast Flagged 2"),
        make_target("ws:fast-3", "Fast Safe 3"),
        make_target("ws:fast-4", "Fast Safe 4"),
        make_target("ws:fast-5", "Fast Safe 5"),
        cached_target,
    ];

    let engine_for_batch = engine.clone();
    let batch_handle = tokio::spawn(async move {
        engine_for_batch
            .evaluate_filter_items(batch_targets)
            .await
            .unwrap()
    });

    // Wait until the slow blocker has entered the server handler.
    tokio::time::timeout(std::time::Duration::from_secs(5), slow_started.notified())
        .await
        .expect("slow card should start evaluating");

    // Collect all 6 non-blocked cards BEFORE releasing the slow card!
    let mut arrived_before_slow: Vec<String> = Vec::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while arrived_before_slow.len() < 6 {
        let ev = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("fast & cached cards must emit before slow card completes")
            .expect("event channel should stay open");
        if let CoreEvent::FilterVerdictsUpdated { verdicts, .. } = ev {
            for verdict in verdicts {
                arrived_before_slow.push(verdict.target_key);
            }
        }
    }

    assert!(
        !batch_handle.is_finished(),
        "batch future must still be running while slow card is blocked"
    );
    assert!(
        !arrived_before_slow.contains(&"ws:slow-0".to_string()),
        "slow card has not been released yet"
    );
    for expected in [
        "ws:cached-0",
        "ws:fast-1",
        "ws:fast-2",
        "ws:fast-3",
        "ws:fast-4",
        "ws:fast-5",
    ] {
        assert!(
            arrived_before_slow.contains(&expected.to_string()),
            "expected {expected} to stream before slow card finishes; got {arrived_before_slow:?}"
        );
    }

    // Release slow card and verify batch response preserves exact original input order.
    slow_release.notify_one();
    let response = batch_handle.await.unwrap();
    let returned_keys: Vec<&str> = response
        .items
        .iter()
        .map(|item| item.target_key.as_str())
        .collect();
    assert_eq!(
        returned_keys,
        vec![
            "ws:slow-0",
            "ws:fast-1",
            "ws:fast-2",
            "ws:fast-3",
            "ws:fast-4",
            "ws:fast-5",
            "ws:cached-0",
        ]
    );

    let slow_event = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(ev) = rx.recv().await {
            if let CoreEvent::FilterVerdictsUpdated { verdicts, .. } = ev {
                if verdicts.iter().any(|v| v.target_key == "ws:slow-0") {
                    return true;
                }
            }
        }
        false
    })
    .await
    .expect("slow card should emit once released");
    assert!(slow_event);

    server_handle.abort();
}

#[tokio::test]
async fn streaming_evaluation_suppresses_writes_and_events_after_mid_batch_invalidation() {
    use tokio::sync::Notify;

    let gate_started = Arc::new(Notify::new());
    let gate_release = Arc::new(Notify::new());
    let started_for_route = gate_started.clone();
    let release_for_route = gate_release.clone();

    let app = Router::new().route(
        "/api/v1/filter/predict",
        post(move |Json(req): Json<RawFilterPredictRequest>| {
            let started = started_for_route.clone();
            let release = release_for_route.clone();
            async move {
                let title = req.title.unwrap_or_default();
                if title.contains("[HOLD]") {
                    started.notify_one();
                    release.notified().await;
                }
                Json(FilterProbabilities {
                    prob: 0.04,
                    gore_prob: 0.01,
                    nsfw_prob: 0.01,
                    text_prob: Some(0.04),
                    title_prob: Some(0.04),
                    ..Default::default()
                })
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = tempdir().unwrap();
    let loading = dir.path().join("addons");
    std::fs::create_dir_all(&loading).unwrap();
    let vpk_path = loading.join("919191.vpk");
    create_test_vpk(
        &vpk_path,
        "[HOLD] Local Mutable Addon V1",
        "Mapper",
        false,
        None,
        b"v1-bytes",
    );

    struct ChannelEventSink {
        tx: tokio::sync::mpsc::UnboundedSender<CoreEvent>,
    }
    impl EventSink for ChannelEventSink {
        fn emit(&self, event: CoreEvent) {
            let _ = self.tx.send(event);
        }
    }

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let sink = Arc::new(ChannelEventSink { tx });
    let engine = Arc::new(make_engine_with_events(
        dir.path(),
        AppConfig {
            loading_dir: loading.to_string_lossy().into_owned(),
            https_only: false,
            filter: ClientFilterConfig {
                enabled: true,
                apply_to_library: true,
                apply_to_workshop: true,
                mode: ClientFilterSourceMode::CustomEndpoint,
                custom_endpoint_url: Some(format!("http://{addr}/api/v1/filter/predict")),
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
        sink,
    ));

    let drain_verdict_keys = |rx: &mut tokio::sync::mpsc::UnboundedReceiver<CoreEvent>| {
        let mut keys = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let CoreEvent::FilterVerdictsUpdated { verdicts, .. } = ev {
                keys.extend(verdicts.into_iter().map(|v| v.target_key));
            }
        }
        keys
    };

    // Case 1: Mid-batch clear_filter_cache() suppresses remaining SQLite writes & FilterVerdictsUpdated events.
    let engine_clear = engine.clone();
    let clear_handle = tokio::spawn(async move {
        engine_clear
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:clear-victim".into(),
                addon_id: None,
                workshop_id: None,
                title: "[HOLD] Clear Victim".into(),
                description: None,
                tags: vec![],
                image_sources: vec![],
                revision_hint: Some("rev-clear".into()),
                bypass_cache: false,
            }])
            .await
            .unwrap()
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), gate_started.notified())
        .await
        .expect("case 1 request should reach server");
    let _ = engine.clear_filter_cache().unwrap();
    let _ = drain_verdict_keys(&mut rx);
    gate_release.notify_one();
    let _ = clear_handle.await.unwrap();

    assert!(
        drain_verdict_keys(&mut rx).is_empty(),
        "mid-batch clear_filter_cache must suppress streamed FilterVerdictsUpdated"
    );
    assert_eq!(
        engine.clear_filter_cache().unwrap().count,
        0,
        "mid-batch clear_filter_cache must suppress SQLite verdict persistence"
    );

    // Case 2: Mid-batch automatic scope disable (apply_to_library = false) suppresses writes & events.
    let snap_v1 = engine.scan().unwrap();
    let addon_v1 = snap_v1.addons[0].clone();
    let target_v1 = l4a_core::filter::build_addon_filter_target(&addon_v1);
    let _ = drain_verdict_keys(&mut rx);

    let engine_disable = engine.clone();
    let target_for_disable = target_v1.clone();
    let disable_handle = tokio::spawn(async move {
        engine_disable
            .evaluate_automatic_filter_items(vec![target_for_disable])
            .await
            .unwrap()
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), gate_started.notified())
        .await
        .expect("case 2 request should reach server");
    let mut disabled_cfg = engine.config();
    disabled_cfg.filter.apply_to_library = false;
    engine.save_config_async(disabled_cfg).await.unwrap();
    let _ = drain_verdict_keys(&mut rx);
    gate_release.notify_one();
    let _ = disable_handle.await.unwrap();

    assert!(
        drain_verdict_keys(&mut rx).is_empty(),
        "mid-batch apply_to_library=false must suppress streamed FilterVerdictsUpdated"
    );
    assert!(
        engine.snapshot().unwrap().cached_filter_verdicts.is_empty(),
        "mid-batch apply_to_library=false must suppress SQLite verdict persistence"
    );

    // Re-enable apply_to_library for Case 3.
    let mut reenabled_cfg = engine.config();
    reenabled_cfg.filter.apply_to_library = true;
    engine.save_config_async(reenabled_cfg).await.unwrap();
    let _ = drain_verdict_keys(&mut rx);

    // Case 3: Mid-batch local addon disk modification + scan() suppresses stale verdict write & event.
    let engine_disk = engine.clone();
    let target_for_disk = target_v1;
    let disk_handle = tokio::spawn(async move {
        engine_disk
            .evaluate_automatic_filter_items(vec![target_for_disk])
            .await
            .unwrap()
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), gate_started.notified())
        .await
        .expect("case 3 request should reach server");
    create_test_vpk(
        &vpk_path,
        "Local Mutable Addon V2 Changed On Disk",
        "Mapper",
        false,
        None,
        b"v2-modified-bytes",
    );
    let _ = engine.scan().unwrap();
    let _ = drain_verdict_keys(&mut rx);
    gate_release.notify_one();
    let _ = disk_handle.await.unwrap();

    assert!(
        drain_verdict_keys(&mut rx).is_empty(),
        "mid-batch local addon disk modification must suppress stale streamed FilterVerdictsUpdated"
    );
    assert!(
        engine.snapshot().unwrap().cached_filter_verdicts.is_empty(),
        "mid-batch local addon disk modification must suppress stale SQLite verdict persistence"
    );

    server_handle.abort();
}

#[tokio::test]
async fn local_stdio_worker_ping_lifecycle_and_config_switch() {
    let py = python_executable();
    let dir = tempdir().unwrap();

    let worker_a = dir.path().join("mock_l4f_a.py");
    std::fs::write(
        &worker_a,
        r#"import json, sys
print(json.dumps({"event": "ready", "model": "MockL4F-A", "version": "1.1.0", "vision_provider": "CPUExecutionProvider"}), flush=True)
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    req = json.loads(line)
    req_id = req.get("id")
    op = req.get("op", "predict")
    if op == "health":
        print(json.dumps({"id": req_id, "status": "ok", "model": "MockL4F-A", "version": "1.1.0", "vision_provider": "CPUExecutionProvider"}), flush=True)
    elif op == "shutdown":
        print(json.dumps({"id": req_id, "status": "shutting_down"}), flush=True)
        break
    elif op == "predict":
        title = (req.get("title") or "").lower()
        p = 0.91 if "nsfw" in title else 0.04
        print(json.dumps({"id": req_id, "prob": p, "gore_prob": 0.01, "nsfw_prob": p}), flush=True)
    else:
        print(json.dumps({"id": req_id, "error": f"unknown op: {op}"}), flush=True)
"#,
    )
    .unwrap();

    let worker_b = dir.path().join("mock_l4f_b.py");
    std::fs::write(
        &worker_b,
        r#"import json, sys
print(json.dumps({"event": "ready", "model": "MockL4F-B", "version": "2.0.0", "vision_provider": "CUDAExecutionProvider"}), flush=True)
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    req = json.loads(line)
    req_id = req.get("id")
    op = req.get("op", "predict")
    if op == "health":
        print(json.dumps({"id": req_id, "status": "ok", "model": "MockL4F-B", "version": "2.0.0", "vision_provider": "CUDAExecutionProvider"}), flush=True)
    elif op == "shutdown":
        print(json.dumps({"id": req_id, "status": "shutting_down"}), flush=True)
        break
    elif op == "predict":
        print(json.dumps({"id": req_id, "prob": 0.03, "gore_prob": 0.01, "nsfw_prob": 0.02}), flush=True)
"#,
    )
    .unwrap();

    let cmd_a = format!("\"{py}\" \"{}\"", worker_a.display());
    let cmd_b = format!("\"{py}\" \"{}\"", worker_b.display());

    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: dir.path().join("loading").to_string_lossy().into_owned(),
            workshop_dir: dir
                .path()
                .join("loading/workshop")
                .to_string_lossy()
                .into_owned(),
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::Local,
                local_command: cmd_a.clone(),
                local_working_dir: Some(dir.path().to_string_lossy().into_owned()),
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::default()),
    );

    // 1. Ephemeral Ping on unsaved draft command B succeeds without starting the saved worker.
    let ping_b = engine
        .test_local_filter_command(
            cmd_b.clone(),
            Some(dir.path().to_string_lossy().into_owned()),
        )
        .await
        .unwrap();
    assert_eq!(ping_b.model_name.as_deref(), Some("MockL4F-B"));
    assert_eq!(ping_b.model_version.as_deref(), Some("2.0.0"));
    assert_eq!(
        ping_b.vision_provider.as_deref(),
        Some("CUDAExecutionProvider")
    );
    assert_eq!(
        engine
            .get_local_filter_status()
            .await
            .unwrap()
            .service_state,
        LocalFilterServiceState::Stopped
    );

    // 2. Start configured worker A and evaluate a flagged item (verifies unimodal follow-up too).
    let started = engine.start_local_filter_service().await.unwrap();
    assert_eq!(started.service_state, LocalFilterServiceState::Running);
    assert_eq!(started.model_name.as_deref(), Some("MockL4F-A"));
    let pid_a = started.running_pid.expect("pid for worker A");

    let target = FilterEvaluationTarget {
        target_key: "ws:stdio-1".into(),
        addon_id: None,
        workshop_id: None,
        title: "NSFW Skin Pack".into(),
        description: Some("Clean description".into()),
        tags: vec![],
        image_sources: vec![],
        revision_hint: Some("r1".into()),
        bypass_cache: false,
    };
    let v1 = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![target.clone()])
            .await
            .unwrap(),
    );
    assert!(v1[0].flagged);
    assert!(v1[0].title_sensitive);
    assert!(!v1[0].description_sensitive);

    // 3. Updating local_command stops worker A automatically; next eval spawns worker B.
    let mut updated = engine.config();
    updated.filter.local_command = cmd_b;
    engine.save_config_async(updated).await.unwrap();
    assert_eq!(
        engine
            .get_local_filter_status()
            .await
            .unwrap()
            .service_state,
        LocalFilterServiceState::Stopped
    );

    let v2 = unwrap_verdicts(engine.evaluate_filter_items(vec![target]).await.unwrap());
    assert!(!v2[0].flagged);
    let after_switch = engine.get_local_filter_status().await.unwrap();
    assert_eq!(after_switch.service_state, LocalFilterServiceState::Running);
    assert_eq!(after_switch.model_name.as_deref(), Some("MockL4F-B"));
    assert_ne!(after_switch.running_pid, Some(pid_a));

    let stopped = engine.stop_local_filter_service().await.unwrap();
    assert_eq!(stopped.service_state, LocalFilterServiceState::Stopped);
    assert_eq!(stopped.running_pid, None);

    engine.shutdown().await;
}

#[tokio::test]
async fn local_stdio_worker_crash_auto_recovery_and_noise_isolation() {
    let py = python_executable();
    let dir = tempdir().unwrap();
    let crash_marker = dir.path().join("crashed_once.marker");
    let worker_py = dir.path().join("flaky_l4f.py");
    std::fs::write(
        &worker_py,
        format!(
            r#"import json, os, sys
MARKER = {marker:?}
print("non-json startup warning from third-party runtime", flush=True)
print(json.dumps({{"event": "ready", "model": "FlakyMock", "version": "1.0.0", "vision_provider": "CPUExecutionProvider"}}), flush=True)
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    req = json.loads(line)
    req_id = req.get("id")
    op = req.get("op", "predict")
    if op == "shutdown":
        print(json.dumps({{"id": req_id, "status": "shutting_down"}}), flush=True)
        break
    if op == "predict":
        if not os.path.exists(MARKER):
            with open(MARKER, "w") as f:
                f.write("1")
            sys.stderr.write("simulated sudden crash\n")
            sys.stderr.flush()
            os._exit(1)
        print("stray warning line before json response", flush=True)
        print(json.dumps({{"id": req_id, "prob": 0.88, "gore_prob": 0.02, "nsfw_prob": 0.88}}), flush=True)
"#,
            marker = crash_marker.to_string_lossy(),
        ),
    )
    .unwrap();

    let engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: dir.path().join("loading").to_string_lossy().into_owned(),
            workshop_dir: dir
                .path()
                .join("loading/workshop")
                .to_string_lossy()
                .into_owned(),
            filter: ClientFilterConfig {
                enabled: true,
                mode: ClientFilterSourceMode::Local,
                local_command: format!("\"{py}\" \"{}\"", worker_py.display()),
                auto_start_local_service: true,
                subdivide_modalities: false,
                ..Default::default()
            },
            ..Default::default()
        },
        Arc::new(MockSteamBridge::default()),
    );

    let first_status = engine.start_local_filter_service().await.unwrap();
    let first_pid = first_status.running_pid.expect("initial pid");

    // First predict crashes worker once, then auto-recovery respawns a fresh worker and succeeds.
    let verdicts = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:crash-recover".into(),
                addon_id: None,
                workshop_id: None,
                title: "Crash Recovery Target".into(),
                description: None,
                tags: vec![],
                image_sources: vec![],
                revision_hint: Some("r1".into()),
                bypass_cache: true,
            }])
            .await
            .unwrap(),
    );
    assert!(verdicts[0].flagged);
    assert!((verdicts[0].probabilities.prob - 0.88).abs() < 1e-4);

    let recovered = engine.get_local_filter_status().await.unwrap();
    assert_eq!(recovered.service_state, LocalFilterServiceState::Running);
    assert_ne!(recovered.running_pid, Some(first_pid));

    // Saving a new valid command immediately after a broken command fails must clear error state
    // and bypass the 3s crash cooldown so evaluation succeeds right away.
    let mut broken_cfg = engine.snapshot().unwrap().config;
    broken_cfg.filter.local_command = format!("\"{py}\" -c \"import sys; sys.exit(1)\"");
    engine.save_config_async(broken_cfg).await.unwrap();
    let failed_batch = engine
        .evaluate_filter_items(vec![FilterEvaluationTarget {
            target_key: "ws:broken-cmd".into(),
            addon_id: None,
            workshop_id: None,
            title: "Broken Command Target".into(),
            description: None,
            tags: vec![],
            image_sources: vec![],
            revision_hint: Some("r1".into()),
            bypass_cache: true,
        }])
        .await
        .unwrap();
    assert!(matches!(
        failed_batch.items[0].outcome,
        FilterTargetOutcome::Failed { .. }
    ));
    assert_eq!(
        engine
            .get_local_filter_status()
            .await
            .unwrap()
            .service_state,
        LocalFilterServiceState::Error
    );

    let mut fixed_cfg = engine.snapshot().unwrap().config;
    fixed_cfg.filter.local_command = format!("\"{py}\" \"{}\"", worker_py.display());
    engine.save_config_async(fixed_cfg).await.unwrap();
    let cleared_status = engine.get_local_filter_status().await.unwrap();
    assert_eq!(
        cleared_status.service_state,
        LocalFilterServiceState::Stopped
    );
    assert!(cleared_status.last_error.is_none());

    let immediate = unwrap_verdicts(
        engine
            .evaluate_filter_items(vec![FilterEvaluationTarget {
                target_key: "ws:fixed-cmd-immediate".into(),
                addon_id: None,
                workshop_id: None,
                title: "Immediate After Fix".into(),
                description: None,
                tags: vec![],
                image_sources: vec![],
                revision_hint: Some("r2".into()),
                bypass_cache: true,
            }])
            .await
            .unwrap(),
    );
    assert!(immediate[0].flagged);

    engine.shutdown().await;
}
