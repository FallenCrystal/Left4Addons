mod support;

use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use image::{ImageBuffer, Rgb};
use l4a_core::steam::MockSteamBridge;
use l4a_core::{EventSink, L4aEngine};
use l4a_protocol::{
    AddonId, AppConfig, ClientFilterConfig, CoreEvent, DashboardSnapshot, ExclusionDisplayLevel,
    FilterDecisionSource, FilterEvaluationBatchResponse, FilterEvaluationTarget, FilterItemVerdict,
    FilterProbabilities, FilterTargetOutcome, InstallState, LocalFilterServiceState,
    LocalFilterStatus, RawFilterPredictRequest, UpsertFilterExclusionRequest, WorkshopId,
};
use serde_json::{json, Value};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::{tempdir, TempDir};
use tokio::sync::{mpsc, Notify};

use support::{create_test_vpk, make_engine_with_events, start_router, RecordedEvents};

fn python_executable() -> &'static str {
    ["python3", "python"]
        .into_iter()
        .find(|c| {
            Command::new(c)
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success())
        })
        .expect("python3 or python is required for stdio filter integration tests")
}

fn write_py_worker(
    dir: &Path,
    file: &str,
    info: (&str, &str, &str),
    setup_py: &str,
    predict_py: &str,
    extra_arg: Option<&str>,
) -> String {
    let py = python_executable();
    let script = dir.join(file);
    let (model, version, provider) = info;
    std::fs::write(
        &script,
        format!(
            r#"import json, sys
INFO = {{"model": {model:?}, "version": {version:?}, "vision_provider": {provider:?}}}
{setup_py}
print(json.dumps({{"event": "ready", **INFO}}), flush=True)
for raw in sys.stdin:
    line = raw.strip()
    if not line: continue
    req = json.loads(line)
    req_id, op = req.get("id"), req.get("op", "predict")
    if op == "health": print(json.dumps({{"id": req_id, "status": "ok", **INFO}}), flush=True)
    elif op == "shutdown":
        print(json.dumps({{"id": req_id, "status": "shutting_down"}}), flush=True)
        break
    elif op == "predict":
{predict_py}
    else: print(json.dumps({{"id": req_id, "error": f"unknown op: {{op}}"}}), flush=True)
"#
        ),
    )
    .unwrap();
    match extra_arg {
        Some(arg) => format!("\"{py}\" \"{}\" \"{arg}\"", script.display()),
        None => format!("\"{py}\" \"{}\"", script.display()),
    }
}

fn http_bridge_command(dir: &Path, url: &str) -> String {
    write_py_worker(
        dir,
        "http_bridge_worker.py",
        ("HttpBridge", "0", "cpu"),
        r#"import urllib.request, urllib.error
from urllib.parse import urlparse
URL = sys.argv[1]
CANDIDATES = [URL] if urlparse(URL).path.rstrip("/").endswith("/predict") else [URL.rstrip("/") + "/api/v1/filter/predict", URL.rstrip("/") + "/predict"]
def predict(body):
    last = None
    for u in CANDIDATES:
        try:
            req = urllib.request.Request(u, data=json.dumps(body).encode(), headers={"Content-Type": "application/json"}, method="POST")
            with urllib.request.urlopen(req, timeout=30) as resp: return json.loads(resp.read())
        except urllib.error.HTTPError as err:
            last = err
            if err.code != 404: break
    raise last"#,
        r#"        body = {k: v for k, v in req.items() if k not in ("id", "op")}
        try:
            out = predict(body)
            out["id"] = req_id
            print(json.dumps(out), flush=True)
        except Exception as err:
            print(json.dumps({"id": req_id, "error": "bridge: %s" % err}), flush=True)"#,
        Some(url),
    )
}

struct DualEventSink {
    recorded: Arc<RecordedEvents>,
    tx: mpsc::UnboundedSender<CoreEvent>,
}

impl EventSink for DualEventSink {
    fn emit(&self, event: CoreEvent) {
        let _ = self.tx.send(event.clone());
        self.recorded.emit(event);
    }
}

struct FilterHarness {
    dir: TempDir,
    loading_dir: PathBuf,
    engine: Arc<L4aEngine>,
    events: Arc<RecordedEvents>,
    rx: mpsc::UnboundedReceiver<CoreEvent>,
}

impl FilterHarness {
    fn new(https_only: bool, configure: impl FnOnce(&Path, &mut ClientFilterConfig)) -> Self {
        let dir = tempdir().unwrap();
        let loading_dir = dir.path().join("addons");
        std::fs::create_dir_all(&loading_dir).unwrap();
        let mut filter = ClientFilterConfig::default();
        configure(dir.path(), &mut filter);
        let events = Arc::new(RecordedEvents::default());
        let (tx, rx) = mpsc::unbounded_channel();
        let sink = Arc::new(DualEventSink {
            recorded: events.clone(),
            tx,
        });
        let engine = Arc::new(make_engine_with_events(
            dir.path(),
            AppConfig {
                loading_dir: loading_dir.to_string_lossy().into_owned(),
                https_only,
                filter,
                ..Default::default()
            },
            Arc::new(MockSteamBridge::new(false)),
            sink,
        ));
        Self {
            dir,
            loading_dir,
            engine,
            events,
            rx,
        }
    }

    fn bridge(
        url: &str,
        https_only: bool,
        loopback: bool,
        configure: impl FnOnce(&mut ClientFilterConfig),
    ) -> Self {
        let h = Self::new(https_only, |dir, cfg| {
            cfg.enabled = true;
            cfg.local_command = http_bridge_command(dir, url);
            configure(cfg);
        });
        if loopback {
            h.engine.set_allow_loopback_image_urls_for_testing(true);
        }
        h
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn write_vpk(&self, file_name: &str, title: &str, payload: &[u8]) -> PathBuf {
        let path = self.loading_dir.join(file_name);
        create_test_vpk(&path, title, "Mapper", false, None, payload);
        path
    }

    async fn eval(&self, targets: Vec<FilterEvaluationTarget>) -> FilterEvaluationBatchResponse {
        self.engine.evaluate_filter_items(targets).await.unwrap()
    }

    async fn eval_ok(&self, targets: Vec<FilterEvaluationTarget>) -> Vec<FilterItemVerdict> {
        let batch = self.eval(targets).await;
        assert!(
            batch.policy_signature.starts_with("pol_"),
            "unexpected policy_signature: {}",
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
                    panic!("target {} failed: {error}", item.target_key)
                }
            })
            .collect()
    }

    async fn eval_one(&self, target: FilterEvaluationTarget) -> FilterItemVerdict {
        self.eval_ok(vec![target]).await.into_iter().next().unwrap()
    }

    fn spawn_eval(
        &self,
        targets: Vec<FilterEvaluationTarget>,
    ) -> tokio::task::JoinHandle<FilterEvaluationBatchResponse> {
        let eng = self.engine.clone();
        tokio::spawn(async move { eng.evaluate_filter_items(targets).await.unwrap() })
    }

    async fn update_filter(&self, f: impl FnOnce(&mut ClientFilterConfig)) {
        let mut cfg = self.engine.config();
        f(&mut cfg.filter);
        self.engine.save_config_nonblocking(cfg).await.unwrap();
    }

    fn upsert_excl(
        &self,
        addon_id: &AddonId,
        display_level: ExclusionDisplayLevel,
        bind_fingerprint: Option<bool>,
        note: Option<&str>,
    ) -> DashboardSnapshot {
        self.engine
            .upsert_filter_exclusion(UpsertFilterExclusionRequest {
                addon_id: addon_id.clone(),
                display_level,
                bind_fingerprint,
                note: note.map(str::to_owned),
            })
            .unwrap()
    }

    fn drain_verdict_keys(&mut self) -> Vec<String> {
        let mut keys = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            if let CoreEvent::FilterVerdictsUpdated { verdicts, .. } = ev {
                keys.extend(verdicts.into_iter().map(|v| v.target_key));
            }
        }
        keys
    }

    async fn status(&self) -> LocalFilterStatus {
        self.engine.get_local_filter_status().await.unwrap()
    }
}

fn eval_target(key: &str, title: &str) -> FilterEvaluationTarget {
    FilterEvaluationTarget {
        target_key: key.into(),
        addon_id: None,
        workshop_id: None,
        title: title.into(),
        description: None,
        tags: Vec::new(),
        image_sources: Vec::new(),
        revision_hint: None,
        bypass_cache: false,
    }
}

trait TargetExt {
    fn desc(self, d: &str) -> Self;
    fn tags(self, tags: &[&str]) -> Self;
    fn images(self, imgs: &[&str]) -> Self;
    fn rev(self, r: &str) -> Self;
    fn bypass(self) -> Self;
}

impl TargetExt for FilterEvaluationTarget {
    fn desc(mut self, d: &str) -> Self {
        self.description = Some(d.into());
        self
    }
    fn tags(mut self, tags: &[&str]) -> Self {
        self.tags = tags.iter().map(|s| (*s).into()).collect();
        self
    }
    fn images(mut self, imgs: &[&str]) -> Self {
        self.image_sources = imgs.iter().map(|s| (*s).into()).collect();
        self
    }
    fn rev(mut self, r: &str) -> Self {
        self.revision_hint = Some(r.into());
        self
    }
    fn bypass(mut self) -> Self {
        self.bypass_cache = true;
        self
    }
}

fn jpeg_response(bytes: Vec<u8>) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "image/jpeg")],
        bytes,
    )
        .into_response()
}

fn make_tiny_jpeg(r: u8, g: u8, b: u8) -> (Vec<u8>, String, String) {
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_pixel(4, 4, Rgb([r, g, b]));
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, image::ImageFormat::Jpeg).unwrap();
    let bytes = cursor.into_inner();
    let b64 = STANDARD.encode(&bytes);
    let data_url = format!("data:image/jpeg;base64,{b64}");
    (bytes, b64, data_url)
}

fn text_probs(p: f32) -> FilterProbabilities {
    FilterProbabilities {
        prob: p,
        gore_prob: 0.01,
        nsfw_prob: p,
        text_prob: Some(p),
        title_prob: Some(p),
        ..Default::default()
    }
}

fn expect_completed(outcome: &FilterTargetOutcome) -> (&FilterItemVerdict, bool) {
    match outcome {
        FilterTargetOutcome::Completed { verdict, complete } => (verdict, *complete),
        other => panic!("expected Completed, got {other:?}"),
    }
}

async fn start_predict_server<F, Fut, R>(path: &str, handler: F) -> String
where
    F: Fn(Json<RawFilterPredictRequest>) -> Fut + Clone + Send + Sync + 'static,
    Fut: std::future::Future<Output = R> + Send,
    R: IntoResponse,
{
    start_router(Router::new().route(path, post(handler))).await
}

async fn start_gated_predict_server(
    path: &str,
    gate_marker: &'static str,
    prob: f32,
) -> (String, Arc<Notify>, Arc<Notify>) {
    let (started, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let (s, r) = (started.clone(), release.clone());
    let url = start_predict_server(path, move |Json(req): Json<RawFilterPredictRequest>| {
        let (s, r) = (s.clone(), r.clone());
        async move {
            let title = req.title.unwrap_or_default();
            if title.contains(gate_marker) {
                s.notify_one();
                r.notified().await;
            }
            Json(text_probs(if title.contains("[FLAG]") {
                0.91
            } else {
                prob
            }))
        }
    })
    .await;
    (url, started, release)
}

#[tokio::test]
async fn evaluator_direct_flag_modality_subdivision_and_cache_end_to_end() {
    let (img1, _, _) = make_tiny_jpeg(20, 180, 40);
    let (img2, img2_b64, _) = make_tiny_jpeg(240, 20, 180);
    let predict_calls = Arc::new(AtomicUsize::new(0));
    let calls_srv = predict_calls.clone();

    let modal = |p, gore, nsfw, txt, title_p, desc, img, per: Vec<f32>| FilterProbabilities {
        prob: p,
        gore_prob: gore,
        nsfw_prob: nsfw,
        text_prob: Some(txt),
        title_prob: Some(title_p),
        description_prob: Some(desc),
        image_prob: Some(img),
        per_image_probs: per,
        ..Default::default()
    };

    let base_url = start_router(
        Router::new()
            .route(
                "/api/v1/filter/predict",
                post(move |Json(req): Json<RawFilterPredictRequest>| {
                    let (calls, img2_b64) = (calls_srv.clone(), img2_b64.clone());
                    async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        let title = req.title.unwrap_or_default();
                        let probs = if title.contains("[LOW]") {
                            modal(0.05, 0.01, 0.04, 0.03, 0.02, 0.02, 0.04, vec![0.04])
                        } else if title.contains("[HIGH_IMG_ONLY]") {
                            FilterProbabilities {
                                image_gore_prob: Some(0.02),
                                image_nsfw_prob: Some(0.88),
                                ..modal(0.89, 0.02, 0.88, 0.03, 0.02, 0.02, 0.89, vec![0.89])
                            }
                        } else if title.contains("[HIGH_TXT_ONLY]") {
                            FilterProbabilities {
                                text_gore_prob: Some(0.01),
                                text_nsfw_prob: Some(0.90),
                                ..modal(0.91, 0.01, 0.90, 0.91, 0.88, 0.04, 0.02, vec![0.02])
                            }
                        } else if title.contains("[MULTI_IMG]") {
                            let per = req
                                .images_base64
                                .iter()
                                .map(|b| if b == &img2_b64 { 0.92 } else { 0.03 })
                                .collect();
                            modal(0.92, 0.02, 0.91, 0.02, 0.02, 0.01, 0.92, per)
                        } else {
                            FilterProbabilities::default()
                        };
                        Json(probs)
                    }
                }),
            )
            .route(
                "/img/safe.jpg",
                get(move || async move { jpeg_response(img1.clone()) }),
            )
            .route(
                "/img/nsfw.jpg",
                get(move || async move { jpeg_response(img2.clone()) }),
            ),
    )
    .await;

    let h = FilterHarness::bridge(&base_url, false, true, |c| {
        c.enable_direct_flag = true;
        c.flag_threshold = 0.72;
        c.subdivide_modalities = true;
        c.modality_threshold = 0.30;
    });

    let (safe_url, nsfw_url) = (
        format!("{base_url}/img/safe.jpg"),
        format!("{base_url}/img/nsfw.jpg"),
    );

    let low = h
        .eval_one(
            eval_target("ws:1001", "[LOW] Normal Campaign Map")
                .desc("A regular 4-chapter co-op campaign")
                .tags(&["Campaign"])
                .images(&[&safe_url]),
        )
        .await;
    assert!(!low.flagged && low.decision_source == FilterDecisionSource::ModelSafe);

    let high_img = h
        .eval_one(
            eval_target("ws:1002", "[HIGH_IMG_ONLY] innocuous skin name")
                .desc("clean text description")
                .tags(&["Survivors"])
                .images(&[&nsfw_url]),
        )
        .await;
    assert!(high_img.flagged && high_img.decision_source == FilterDecisionSource::ModelDirectFlag);
    assert!(high_img.image_sensitive && !high_img.text_sensitive);
    assert_eq!(
        (
            &high_img.evaluated_image_indices,
            &high_img.sensitive_image_indices
        ),
        (&vec![0], &vec![0])
    );

    let sub = h
        .eval_ok(vec![
            eval_target("ws:1005", "[HIGH_TXT_ONLY] Explicit R18 Title")
                .desc("Innocent body text")
                .tags(&["Skin"])
                .images(&[&safe_url]),
            eval_target("ws:1006", "[MULTI_IMG] Pack With Mixed Screenshots")
                .desc("Pack of textures")
                .tags(&["Skin"])
                .images(&[&safe_url, &nsfw_url]),
        ])
        .await;
    assert!(
        sub[0].flagged
            && sub[0].text_sensitive
            && sub[0].title_sensitive
            && !sub[0].description_sensitive
            && !sub[0].image_sensitive
            && sub[0].sensitive_image_indices.is_empty()
    );
    assert!(sub[1].flagged && !sub[1].text_sensitive && sub[1].image_sensitive);
    assert_eq!(
        (
            &sub[1].evaluated_image_indices,
            &sub[1].sensitive_image_indices
        ),
        (&vec![0, 1], &vec![1])
    );

    let calls_before = predict_calls.load(Ordering::SeqCst);
    let cached = h
        .eval_one(
            eval_target("ws:1006", "[MULTI_IMG] Pack With Mixed Screenshots")
                .desc("Pack of textures")
                .tags(&["Skin"])
                .images(&[&safe_url, &nsfw_url]),
        )
        .await;
    assert_eq!(cached.sensitive_image_indices, vec![1]);
    assert_eq!(predict_calls.load(Ordering::SeqCst), calls_before);
    assert_eq!(h.engine.snapshot().unwrap().cached_filter_verdicts.len(), 4);
    assert_eq!(h.engine.clear_filter_cache().unwrap().count, 4);
}

#[test]
fn library_exclusions_and_vpk_fingerprint_invalidation() {
    let h = FilterHarness::new(false, |_, _| {});
    h.write_vpk(
        "123456.vpk",
        "Trusted Survivor Skin",
        b"v1-original-payload",
    );

    let snap1 = h.engine.scan().unwrap();
    let addon = &snap1.addons[0];
    let hash_v1 = addon.content_hash.clone().expect("installed VPK has hash");

    let snap_with_excl = h.upsert_excl(
        &addon.id,
        ExclusionDisplayLevel::BlurImage,
        Some(true),
        Some("Safe skin verified manually"),
    );
    let excl = &snap_with_excl.filter_exclusions[0];
    assert_eq!(excl.addon_id, addon.id);
    assert_eq!(excl.display_level, ExclusionDisplayLevel::BlurImage);
    assert!(excl.bind_fingerprint && excl.fingerprint_valid);
    assert_eq!(excl.bound_fingerprint.as_deref(), Some(hash_v1.as_str()));
    assert_eq!(excl.current_fingerprint.as_deref(), Some(hash_v1.as_str()));

    h.write_vpk(
        "123456.vpk",
        "Trusted Survivor Skin",
        b"v2-modified-payload-with-different-bytes",
    );
    let invalidated = &h.engine.scan().unwrap().filter_exclusions[0];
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

    let edited = &h
        .upsert_excl(
            &invalidated.addon_id,
            ExclusionDisplayLevel::HideText,
            None,
            invalidated.note.as_deref(),
        )
        .filter_exclusions[0];
    assert_eq!(edited.display_level, ExclusionDisplayLevel::HideText);
    assert!(edited.bind_fingerprint && !edited.fingerprint_valid);
    assert_eq!(edited.bound_fingerprint, invalidated.bound_fingerprint);
    assert!(h
        .engine
        .delete_filter_exclusion(&addon.id)
        .unwrap()
        .filter_exclusions
        .is_empty());
}

#[tokio::test]
async fn large_preview_images_are_passed_through_unchanged_to_the_filter() {
    let big: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_pixel(5000, 400, Rgb([30, 60, 90]));
    let mut png = Cursor::new(Vec::new());
    big.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let expected_b64 = STANDARD.encode(png.into_inner());
    let big_data_url = format!("data:image/png;base64,{expected_b64}");

    let seen_payloads = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_ref = seen_payloads.clone();
    let base_url = start_predict_server(
        "/predict",
        move |Json(req): Json<RawFilterPredictRequest>| {
            let seen_ref = seen_ref.clone();
            async move {
                seen_ref.lock().unwrap().extend(req.images_base64);
                Json(json!({ "prob": 0.02, "gore_prob": 0.01, "nsfw_prob": 0.02 }))
            }
        },
    )
    .await;

    let h = FilterHarness::bridge(&base_url, true, false, |_| {});
    let v = h
        .eval_one(eval_target("ws:9002", "Huge Screenshot Map").images(&[&big_data_url]))
        .await;
    assert!(v.complete && v.evaluated_image_indices == vec![0]);
    let seen = seen_payloads.lock().unwrap().clone();
    assert!(!seen.is_empty() && seen.iter().all(|b64| b64 == &expected_b64));
}

#[tokio::test]
async fn direct_flag_disabled_returns_model_safe() {
    let base_url = start_predict_server("/api/v1/filter/predict", |_| async {
        Json(text_probs(0.96))
    })
    .await;
    let h = FilterHarness::bridge(&base_url, false, false, |c| {
        c.enable_direct_flag = false;
        c.flag_threshold = 0.72;
    });
    let v = h
        .eval_one(eval_target("ws:2001", "[DIRECT_OFF] High Score Mod"))
        .await;
    assert!(!v.flagged && v.decision_source == FilterDecisionSource::ModelSafe);
}

#[tokio::test]
async fn batch_partial_failure_dedup_fail_open_cache_guard_and_snapshot_verdicts() {
    let (nsfw_jpeg, nsfw_b64, _) = make_tiny_jpeg(240, 20, 180);
    let img_available = Arc::new(AtomicBool::new(false));
    let predict_calls = Arc::new(AtomicUsize::new(0));
    let (img_flag, calls_srv) = (img_available.clone(), predict_calls.clone());

    let base_url = start_router(
        Router::new()
            .route(
                "/predict",
                post(move |Json(req): Json<RawFilterPredictRequest>| {
                    let (calls, nsfw_b64) = (calls_srv.clone(), nsfw_b64.clone());
                    async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        let title = req.title.unwrap_or_default();
                        if title.contains("[SERVER_BOOM]") {
                            return (
                                StatusCode::INTERNAL_SERVER_ERROR,
                                Json(json!({"error": "simulated backend failure"})),
                            )
                                .into_response();
                        }
                        let has_nsfw = req.images_base64.iter().any(|b| b == &nsfw_b64);
                        let p = if has_nsfw || title.contains("[FLAG_ME]") {
                            0.91
                        } else {
                            0.04
                        };
                        let text_p = if title.contains("[FLAG_ME]") {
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
                                text_prob: Some(text_p),
                                title_prob: Some(text_p),
                                image_prob: has_nsfw.then_some(0.91),
                                per_image_probs: if has_nsfw { vec![0.91] } else { vec![] },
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
                    let (ready, bytes) = (img_flag.load(Ordering::SeqCst), nsfw_jpeg.clone());
                    async move {
                        if !ready {
                            (StatusCode::SERVICE_UNAVAILABLE, Vec::<u8>::new()).into_response()
                        } else {
                            jpeg_response(bytes)
                        }
                    }
                }),
            ),
    )
    .await;

    let h = FilterHarness::bridge(&format!("{base_url}/predict"), true, true, |_| {});
    let dup_target = eval_target("addon:workshop:3001", "Clean Map");
    let batch_res = h
        .eval(vec![
            dup_target.clone(),
            dup_target.clone(),
            eval_target("addon:workshop:3002", "[SERVER_BOOM] Broken Item"),
            eval_target("addon:workshop:3003", "[FLAG_ME] Adult Mod"),
        ])
        .await;

    let keys: Vec<_> = batch_res
        .items
        .iter()
        .map(|i| i.target_key.as_str())
        .collect();
    assert_eq!(
        keys,
        [
            "addon:workshop:3001",
            "addon:workshop:3001",
            "addon:workshop:3002",
            "addon:workshop:3003",
        ]
    );
    assert!(matches!(
        &batch_res.items[0].outcome,
        FilterTargetOutcome::Completed { verdict, complete: true } if !verdict.flagged && verdict.complete
    ));
    assert!(matches!(
        &batch_res.items[2].outcome,
        FilterTargetOutcome::Failed { error } if error.contains("500")
    ));
    assert!(matches!(
        &batch_res.items[3].outcome,
        FilterTargetOutcome::Completed { verdict, complete: true } if verdict.flagged && verdict.complete
    ));
    assert_eq!(predict_calls.load(Ordering::SeqCst), 3);

    let snap = h.engine.snapshot().unwrap();
    assert_eq!(snap.filter_policy_signature, batch_res.policy_signature);
    let streamed_keys: Vec<String> = h
        .events
        .drain()
        .into_iter()
        .filter_map(|ev| match ev {
            CoreEvent::FilterVerdictsUpdated {
                verdicts,
                policy_signature: Some(sig),
                cache_generation,
            } if sig == snap.filter_policy_signature
                && cache_generation == snap.filter_cache_generation =>
            {
                Some(
                    verdicts
                        .into_iter()
                        .map(|v| v.target_key)
                        .collect::<Vec<_>>(),
                )
            }
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(streamed_keys.len(), 2);
    assert!(
        streamed_keys.contains(&"addon:workshop:3001".to_string())
            && streamed_keys.contains(&"addon:workshop:3003".to_string())
    );
    assert_eq!(snap.cached_filter_verdicts.len(), 2);

    let flaky_url = format!("{base_url}/flaky-nsfw.jpg");
    let first_try = h
        .eval(vec![eval_target(
            "ws:3099",
            "Innocent Title With NSFW Preview",
        )
        .images(&[&flaky_url])])
        .await;
    let (verdict, complete) = expect_completed(&first_try.items[0].outcome);
    assert!(!verdict.flagged && !complete && !verdict.complete);
    assert!(!h
        .events
        .drain()
        .iter()
        .any(|ev| matches!(ev, CoreEvent::FilterVerdictsUpdated { .. })));

    img_available.store(true, Ordering::SeqCst);
    let second_try = h
        .eval_one(eval_target("ws:3099", "Innocent Title With NSFW Preview").images(&[&flaky_url]))
        .await;
    assert!(second_try.flagged && second_try.complete);

    h.update_filter(|c| c.flag_threshold = 0.65).await;
    let _ = h.eval(vec![dup_target]).await;
    assert_eq!(h.engine.clear_filter_cache().unwrap().count, 1);
}

#[test]
fn local_non_workshop_vpk_in_place_edit_migrates_unbound_and_bound_exclusions() {
    let h = FilterHarness::new(false, |_, _| {});
    h.write_vpk(
        "custom_survivor_alpha.vpk",
        "Local Alpha Skin",
        b"alpha-v1-bytes",
    );
    h.write_vpk(
        "custom_survivor_beta.vpk",
        "Local Beta Skin",
        b"beta-v1-bytes",
    );

    let find_by_name = |snap: &DashboardSnapshot, name: &str| {
        snap.addons
            .iter()
            .find(|a| {
                a.install_state == InstallState::Installed
                    && a.current_file_name.as_deref() == Some(name)
            })
            .unwrap()
            .clone()
    };
    let snap1 = h.engine.scan().unwrap();
    let (alpha_v1, beta_v1) = (
        find_by_name(&snap1, "custom_survivor_alpha.vpk"),
        find_by_name(&snap1, "custom_survivor_beta.vpk"),
    );
    assert!(alpha_v1.workshop_id.is_none() && alpha_v1.id.as_str().starts_with("hash:"));
    assert!(beta_v1.workshop_id.is_none() && beta_v1.id.as_str().starts_with("hash:"));
    let beta_hash_v1 = beta_v1.content_hash.clone().unwrap();

    h.upsert_excl(
        &alpha_v1.id,
        ExclusionDisplayLevel::HideImage,
        Some(false),
        Some("Unbound local exclusion"),
    );
    h.upsert_excl(
        &beta_v1.id,
        ExclusionDisplayLevel::BlurImage,
        Some(true),
        Some("Bound local exclusion"),
    );

    h.write_vpk(
        "custom_survivor_alpha.vpk",
        "Local Alpha Skin",
        b"alpha-v2-modified-payload",
    );
    h.write_vpk(
        "custom_survivor_beta.vpk",
        "Local Beta Skin",
        b"beta-v2-modified-payload",
    );

    let snap2 = h.engine.scan().unwrap();
    let (alpha_v2, beta_v2) = (
        find_by_name(&snap2, "custom_survivor_alpha.vpk"),
        find_by_name(&snap2, "custom_survivor_beta.vpk"),
    );
    assert_ne!(alpha_v1.id, alpha_v2.id);
    assert_ne!(beta_v1.id, beta_v2.id);
    assert_eq!(snap2.filter_exclusions.len(), 2);

    let excl_alpha = snap2
        .filter_exclusions
        .iter()
        .find(|e| e.addon_id == alpha_v2.id)
        .unwrap();
    assert!(!excl_alpha.bind_fingerprint && excl_alpha.fingerprint_valid);

    let excl_beta = snap2
        .filter_exclusions
        .iter()
        .find(|e| e.addon_id == beta_v2.id)
        .unwrap();
    assert!(excl_beta.bind_fingerprint && !excl_beta.fingerprint_valid);
    assert_eq!(
        excl_beta.bound_fingerprint.as_deref(),
        Some(beta_hash_v1.as_str())
    );
    assert_eq!(excl_beta.current_fingerprint, beta_v2.content_hash);
}

#[tokio::test]
async fn ssrf_loopback_blocked_by_default_and_max_images_clamped_on_toml_load() {
    let dir = tempdir().unwrap();
    let settings_path = dir.path().join("settings.toml");
    std::fs::write(&settings_path, "loadingDir = \"\"\nworkshopDir = \"\"\n[filter]\nenabled = true\nlocalCommand = \"python l4filter.py --stdio\"\nmaxImages = 99\npreset = \"strict\"\n").unwrap();
    let loaded = l4a_core::load_config(&settings_path).unwrap();
    assert!(loaded.filter.enabled && loaded.filter.max_images == 8);

    let loopback_img_hits = Arc::new(AtomicUsize::new(0));
    let hits_ref = loopback_img_hits.clone();
    let (jpeg, _, _) = make_tiny_jpeg(250, 10, 10);

    let base_url = start_router(
        Router::new()
            .route(
                "/secret-internal.jpg",
                get(move || {
                    let (hits, bytes) = (hits_ref.clone(), jpeg.clone());
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        jpeg_response(bytes)
                    }
                }),
            )
            .route(
                "/predict",
                post(|Json(req): Json<RawFilterPredictRequest>| async move {
                    assert!(req.images_base64.is_empty() && req.image_base64.is_none());
                    Json(FilterProbabilities {
                        prob: 0.05,
                        gore_prob: 0.01,
                        nsfw_prob: 0.04,
                        ..Default::default()
                    })
                }),
            ),
    )
    .await;

    let h = FilterHarness::bridge(&format!("{base_url}/predict"), true, false, |_| {});
    let _ = h
        .eval(vec![eval_target("ws:8888", "SSRF Probe Addon")
            .images(&[
                &format!("{base_url}/secret-internal.jpg"),
                "http://169.254.169.254/latest/meta-data/",
                "https://evil.example.com/track.jpg",
            ])
            .bypass()])
        .await;
    assert_eq!(loopback_img_hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn raw_predict_snake_case_wire_format_through_stdio_workers() {
    let (_, _, safe_data_url) = make_tiny_jpeg(10, 200, 10);
    let (_, nsfw_b64, nsfw_data_url) = make_tiny_jpeg(245, 12, 195);
    let strict_nsfw_b64 = nsfw_b64.clone();
    let saw_snake_images = Arc::new(AtomicUsize::new(0));
    let saw_ref = saw_snake_images.clone();

    let base_url = start_router(Router::new().route(
        "/predict",
        post(move |Json(raw): Json<Value>| {
            let (strict_nsfw_b64, saw_ref) = (strict_nsfw_b64.clone(), saw_ref.clone());
            async move {
                if ["imagesBase64", "imageBase64", "imageUrls"]
                    .iter()
                    .any(|k| raw.get(*k).is_some())
                {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({"error": "camelCase keys rejected"})),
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
                let p = if imgs
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|s| s == strict_nsfw_b64)
                {
                    0.91
                } else {
                    0.02
                };
                (
                    StatusCode::OK,
                    Json(json!({ "prob": p, "gore_prob": 0.01, "nsfw_prob": p })),
                )
                    .into_response()
            }
        }),
    ))
    .await;

    let h = FilterHarness::bridge(&base_url, false, false, |c| {
        c.subdivide_modalities = true;
        c.modality_threshold = 0.30;
    });
    let custom = h
        .eval_one(
            eval_target("ws:9100", "Clean Title")
                .desc("Clean desc")
                .tags(&["Skin"])
                .images(&[&safe_data_url, &nsfw_data_url])
                .rev("rev-custom"),
        )
        .await;
    assert!(
        custom.flagged
            && custom.evaluated_image_indices == vec![0, 1]
            && custom.sensitive_image_indices == vec![1]
    );
    assert!(saw_snake_images.load(Ordering::SeqCst) >= 3);

    let worker_cmd = write_py_worker(
        h.path(),
        "strict_snake_stdio.py",
        ("MockSnakeModel", "1.0.0", "CPUExecutionProvider"),
        "",
        &format!(
            r#"        if "imagesBase64" in req or "imageBase64" in req:
            print(json.dumps({{"id": req_id, "error": "camelCase image field rejected"}}), flush=True)
            continue
        imgs = req.get("images_base64") or []
        p = 0.93 if "{nsfw_b64}" in imgs else 0.02
        print(json.dumps({{"id": req_id, "prob": p, "gore_prob": 0.01, "nsfw_prob": p}}), flush=True)"#
        ),
        None,
    );
    h.update_filter(|c| {
        c.local_command = worker_cmd;
        c.max_images = 4;
    })
    .await;
    h.engine.start_local_filter_service().await.unwrap();
    let local = h
        .eval_one(
            eval_target("ws:9101", "Clean Local Addon")
                .desc("Clean local desc")
                .tags(&["Skin"])
                .images(&[&safe_data_url, &nsfw_data_url])
                .rev("rev-local"),
        )
        .await;
    assert!(
        local.flagged
            && local.evaluated_image_indices == vec![0, 1]
            && local.sensitive_image_indices == vec![1]
    );
    h.engine.shutdown().await;
}

#[tokio::test]
async fn in_place_addon_vpk_rescan_invalidates_snapshot_cached_filter_verdict() {
    let base_url = start_predict_server(
        "/predict",
        |Json(req): Json<RawFilterPredictRequest>| async move {
            Json(text_probs(
                if req.title.as_deref().unwrap_or("").contains("Explicit V2") {
                    0.94
                } else {
                    0.03
                },
            ))
        },
    )
    .await;

    let h = FilterHarness::bridge(&format!("{base_url}/predict"), false, false, |_| {});
    h.write_vpk("777888.vpk", "Safe V1 Survivor", b"v1-safe-bytes");

    let snap1 = h.engine.scan().unwrap();
    assert_eq!(snap1.addons[0].id.as_str(), "ws:777888");

    let target_v1 = l4a_core::filter::build_addon_filter_target(&snap1.addons[0]);
    let expected_rev_v1 = target_v1.revision_hint.clone();
    let v1 = h.eval_one(target_v1).await;
    assert!(!v1.flagged && v1.revision_hint == expected_rev_v1);
    assert_eq!(
        h.engine.snapshot().unwrap().cached_filter_verdicts[0].revision_hint,
        expected_rev_v1
    );

    h.write_vpk(
        "777888.vpk",
        "Explicit V2 Survivor",
        b"v2-modified-nsfw-bytes-longer",
    );
    let snap2 = h.engine.scan().unwrap();
    assert!(snap2.cached_filter_verdicts.is_empty());

    let v2 = h
        .eval_one(l4a_core::filter::build_addon_filter_target(
            &snap2.addons[0],
        ))
        .await;
    assert!(v2.flagged);
    assert_eq!(h.engine.snapshot().unwrap().cached_filter_verdicts.len(), 1);
}

#[tokio::test]
async fn gallery_slot_mapping_with_404_gap_incomplete_safe_and_failed_outcomes() {
    let (safe_jpeg, _, _) = make_tiny_jpeg(20, 210, 30);
    let (nsfw_jpeg, nsfw_b64, _) = make_tiny_jpeg(250, 15, 200);

    let base_url = start_router(
        Router::new()
            .route(
                "/predict",
                post(move |Json(req): Json<RawFilterPredictRequest>| {
                    let nsfw_b64 = nsfw_b64.clone();
                    async move {
                        if req.title.as_deref().unwrap_or("").contains("[HARD_FAIL]") {
                            return (
                                StatusCode::BAD_GATEWAY,
                                Json(json!({"error": "upstream down"})),
                            )
                                .into_response();
                        }
                        let per: Vec<f32> = req
                            .images_base64
                            .iter()
                            .map(|b| if b == &nsfw_b64 { 0.94 } else { 0.02 })
                            .collect();
                        let max_img = per.iter().copied().fold(0.0_f32, f32::max);
                        (
                            StatusCode::OK,
                            Json(FilterProbabilities {
                                prob: max_img.max(0.02),
                                gore_prob: 0.01,
                                nsfw_prob: max_img.max(0.02),
                                text_prob: Some(0.02),
                                title_prob: Some(0.02),
                                image_prob: (!per.is_empty()).then_some(max_img),
                                per_image_probs: per,
                                ..Default::default()
                            }),
                        )
                            .into_response()
                    }
                }),
            )
            .route(
                "/img/missing_0.jpg",
                get(|| async { (StatusCode::NOT_FOUND, Vec::<u8>::new()) }),
            )
            .route(
                "/img/safe_1.jpg",
                get(move || async move { jpeg_response(safe_jpeg.clone()) }),
            )
            .route(
                "/img/nsfw_2.jpg",
                get(move || async move { jpeg_response(nsfw_jpeg.clone()) }),
            ),
    )
    .await;

    let h = FilterHarness::bridge(&format!("{base_url}/predict"), false, true, |c| {
        c.subdivide_modalities = true;
        c.modality_threshold = 0.30;
    });
    let (u0, u1, u2) = (
        format!("{base_url}/img/missing_0.jpg"),
        format!("{base_url}/img/safe_1.jpg"),
        format!("{base_url}/img/nsfw_2.jpg"),
    );

    let batch = h
        .eval(vec![
            eval_target("ws:slot-flagged", "Gallery With Missing Cover")
                .images(&[&u0, &u1, &u2])
                .rev("r1"),
            eval_target(
                "ws:slot-incomplete-safe",
                "Safe Item With Missing Gallery Slot",
            )
            .images(&[&u0, &u1])
            .rev("r1"),
            eval_target("ws:slot-failed", "[HARD_FAIL] Broken Upstream").rev("r1"),
        ])
        .await;

    let (v0, c0) = expect_completed(&batch.items[0].outcome);
    assert!(
        v0.flagged
            && !c0
            && !v0.complete
            && v0.evaluated_image_indices == vec![1, 2]
            && v0.sensitive_image_indices == vec![2]
    );
    let (v1, c1) = expect_completed(&batch.items[1].outcome);
    assert!(
        !v1.flagged
            && !c1
            && !v1.complete
            && v1.evaluated_image_indices == vec![1]
            && v1.sensitive_image_indices.is_empty()
    );
    assert!(matches!(
        &batch.items[2].outcome,
        FilterTargetOutcome::Failed { error } if error.contains("502")
    ));
    assert!(h
        .engine
        .snapshot()
        .unwrap()
        .cached_filter_verdicts
        .is_empty());
}

#[tokio::test]
async fn mixed_local_and_remote_images_preserve_exact_gallery_slot_order() {
    let (safe_jpeg, _, _) = make_tiny_jpeg(25, 200, 25);
    let (_, nsfw_b64, nsfw_data_url) = make_tiny_jpeg(245, 25, 210);

    let base_url = start_router(
        Router::new()
            .route(
                "/api/v1/filter/predict",
                post(move |Json(raw): Json<Value>| {
                    let nsfw_b64 = nsfw_b64.clone();
                    async move {
                        assert!(raw.get("imageUrls").is_none() && raw.get("image_urls").is_none());
                        let req: RawFilterPredictRequest = serde_json::from_value(raw).unwrap();
                        let per: Vec<f32> = req
                            .images_base64
                            .iter()
                            .map(|b| if b == &nsfw_b64 { 0.93 } else { 0.02 })
                            .collect();
                        Json(FilterProbabilities {
                            prob: 0.93,
                            gore_prob: 0.01,
                            nsfw_prob: 0.93,
                            text_prob: Some(0.02),
                            title_prob: Some(0.02),
                            image_prob: Some(0.93),
                            per_image_probs: per,
                            ..Default::default()
                        })
                    }
                }),
            )
            .route(
                "/remote-safe-slot0.jpg",
                get(move || async move { jpeg_response(safe_jpeg.clone()) }),
            ),
    )
    .await;

    let h = FilterHarness::bridge(&base_url, false, true, |c| {
        c.subdivide_modalities = true;
        c.modality_threshold = 0.30;
    });
    let v = h
        .eval_one(
            eval_target("ws:mixed-gallery-slots", "Mixed Gallery Item")
                .images(&[&format!("{base_url}/remote-safe-slot0.jpg"), &nsfw_data_url]),
        )
        .await;
    assert_eq!(v.evaluated_image_indices, vec![0, 1]);
    assert_eq!(v.sensitive_image_indices, vec![1]);
}

#[tokio::test]
async fn late_finishing_old_policy_evaluation_never_prunes_active_policy_cache() {
    let (base_url, slow_entered, slow_release) =
        start_gated_predict_server("/predict", "[SLOW_OLD_POLICY]", 0.80).await;
    let h = FilterHarness::bridge(&format!("{base_url}/predict"), false, false, |c| {
        c.flag_threshold = 0.72
    });

    let slow_task = h.spawn_eval(vec![eval_target(
        "ws:slow-old",
        "[SLOW_OLD_POLICY] In-Flight Item",
    )]);
    slow_entered.notified().await;
    h.update_filter(|c| c.flag_threshold = 0.55).await;
    let fast_task = h.spawn_eval(vec![eval_target("ws:fast-new", "Active Policy Item")]);
    tokio::time::sleep(Duration::from_millis(200)).await;

    slow_release.notify_one();
    let (slow_batch, fast_batch) = (slow_task.await.unwrap(), fast_task.await.unwrap());
    let active_sig = fast_batch.policy_signature.clone();
    assert_ne!(slow_batch.policy_signature, active_sig);

    let snap = h.engine.snapshot().unwrap();
    assert_eq!(snap.filter_policy_signature, active_sig);
    assert_eq!(snap.cached_filter_verdicts.len(), 1);
    assert_eq!(snap.cached_filter_verdicts[0].target_key, "ws:fast-new");

    let stale_task = h.spawn_eval(vec![eval_target(
        "ws:before-clear",
        "[SLOW_OLD_POLICY] Waiting during cache clear",
    )]);
    slow_entered.notified().await;
    let cleared = h.engine.clear_filter_cache().unwrap();
    assert_eq!(cleared.count, 1);
    slow_release.notify_one();
    let stale = stale_task.await.unwrap();
    assert_eq!(stale.policy_signature, active_sig);
    assert!(stale.cache_generation < cleared.cache_generation);
    assert!(matches!(
        stale.items[0].outcome,
        FilterTargetOutcome::Failed { .. }
    ));
    assert!(h
        .engine
        .snapshot()
        .unwrap()
        .cached_filter_verdicts
        .is_empty());
}

#[tokio::test]
async fn malformed_unicode_data_urls_do_not_panic_and_concurrent_ipc_batches_are_bounded() {
    let (in_flight, peak_in_flight) =
        (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (in_flight_ref, peak_ref) = (in_flight.clone(), peak_in_flight.clone());

    let base_url = start_predict_server("/predict", move |_| {
        let (in_flight, peak) = (in_flight_ref.clone(), peak_ref.clone());
        async move {
            let cur = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(cur, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(35)).await;
            in_flight.fetch_sub(1, Ordering::SeqCst);
            Json(text_probs(0.04))
        }
    })
    .await;

    let h = FilterHarness::bridge(&format!("{base_url}/predict"), false, false, |_| {});
    let unicode_batch = h
        .eval(vec![eval_target(
            "ws:unicode-malformed",
            "Unicode Malformed Data URL Test",
        )
        .images(&["data:中文;base64,AAA", "data:image/中文;base64,AAA", "中文"])
        .bypass()])
        .await;
    let (verdict, complete) = expect_completed(&unicode_batch.items[0].outcome);
    assert!(!verdict.flagged && !complete && !verdict.complete);

    let handles: Vec<_> = (0..3)
        .map(|b| {
            h.spawn_eval(
                (0..4)
                    .map(|i| {
                        eval_target(
                            &format!("ws:conc-{b}-{i}"),
                            &format!("Concurrent Item {b}-{i}"),
                        )
                    })
                    .collect(),
            )
        })
        .collect();
    for handle in handles {
        assert_eq!(handle.await.unwrap().items.len(), 4);
    }
    assert!(peak_in_flight.load(Ordering::SeqCst) <= 4);
}

#[tokio::test]
async fn ws_target_with_addon_id_caches_cleanly_and_startup_failure_enters_error_cooldown() {
    let predict_calls = Arc::new(AtomicUsize::new(0));
    let calls_srv = predict_calls.clone();
    let base_url = start_predict_server("/predict", move |_| {
        let calls = calls_srv.clone();
        async move {
            calls.fetch_add(1, Ordering::SeqCst);
            Json(json!({ "prob": 0.12, "gore_prob": 0.05, "nsfw_prob": 0.10 }))
        }
    })
    .await;

    let h = FilterHarness::bridge(&format!("{base_url}/predict"), false, false, |_| {});
    h.write_vpk(
        "safe_campaign.vpk",
        "Safe Campaign",
        b"safe-campaign-payload",
    );
    let addon = h.engine.scan().unwrap().addons.into_iter().next().unwrap();

    let ws_target = FilterEvaluationTarget {
        addon_id: Some(addon.id),
        workshop_id: Some(WorkshopId(123456)),
        ..eval_target("ws:123456", "Workshop Mirror Item")
            .desc("Clean description")
            .tags(&["Campaign"])
            .rev("1763900000:Workshop Mirror Item:imgs=1:https://images.steamusercontent.com/ugc/1/a.jpg")
    };
    assert_eq!(h.eval(vec![ws_target.clone()]).await.items.len(), 1);
    assert_eq!(h.eval(vec![ws_target]).await.items.len(), 1);
    assert_eq!(predict_calls.load(Ordering::SeqCst), 1);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let failing_cmd = h.path().join("failing_filter.sh");
        std::fs::write(&failing_cmd, "#!/usr/bin/env sh\necho 'boom' >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&failing_cmd, std::fs::Permissions::from_mode(0o700)).unwrap();

        h.update_filter(|c| {
            c.local_command = format!("\"{}\"", failing_cmd.display());
            c.auto_start_local_service = true;
        })
        .await;

        let local_target = eval_target("ws:auto-start-fail", "Auto Start Failure Probe").bypass();
        assert!(matches!(
            &h.eval(vec![local_target.clone()]).await.items[0].outcome,
            FilterTargetOutcome::Failed { error } if error.contains("boom")
        ));
        assert_eq!(
            h.status().await.service_state,
            LocalFilterServiceState::Error
        );
        assert!(matches!(
            &h.eval(vec![local_target]).await.items[0].outcome,
            FilterTargetOutcome::Failed { error } if error.contains("冷却")
        ));
    }
}

#[tokio::test]
async fn image_disabled_does_not_fabricate_zero_image_scores() {
    let image_only_probes = Arc::new(AtomicUsize::new(0));
    let probes_srv = image_only_probes.clone();

    let base_url = start_router(Router::new().route(
        "/api/v1/filter/predict",
        post(move |Json(body): Json<Value>| {
            let probes = probes_srv.clone();
            async move {
                if !body
                    .get("title")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| !s.trim().is_empty())
                {
                    probes.fetch_add(1, Ordering::SeqCst);
                    return Json(json!({ "prob": 0.0, "goreProb": 0.0, "nsfwProb": 0.0 }));
                }
                Json(json!({
                    "prob": 0.91, "goreProb": 0.10, "nsfwProb": 0.91,
                    "textProb": 0.91, "titleProb": 0.91
                }))
            }
        }),
    ))
    .await;

    let h = FilterHarness::bridge(
        &format!("{base_url}/api/v1/filter/predict"),
        false,
        false,
        |c| {
            c.enable_direct_flag = true;
            c.flag_threshold = 0.72;
            c.subdivide_modalities = true;
            c.modality_threshold = 0.30;
        },
    );

    let png_data_url = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X2dIAAAAASUVORK5CYII=";
    let verdict = h
        .eval_one(
            eval_target("ws:custom-img-disabled", "Sensitive Custom Endpoint Title")
                .images(&[png_data_url])
                .bypass(),
        )
        .await;
    assert_eq!(image_only_probes.load(Ordering::SeqCst), 0);
    assert!(verdict.flagged && verdict.decision_source == FilterDecisionSource::ModelDirectFlag);
    assert!(
        verdict.probabilities.image_prob.is_none()
            && verdict.probabilities.per_image_probs.is_empty()
    );
    assert!(
        verdict.text_sensitive
            && !verdict.image_sensitive
            && verdict.evaluated_image_indices.is_empty()
    );
}

#[tokio::test]
async fn streaming_evaluation_emits_cached_cards_without_waiting_for_slow_cards() {
    let (base_url, slow_started, slow_release) =
        start_gated_predict_server("/api/v1/filter/predict", "[SLOW_BLOCKER]", 0.04).await;
    let mut h = FilterHarness::bridge(
        &format!("{base_url}/api/v1/filter/predict"),
        false,
        false,
        |_| {},
    );
    let cached_target = eval_target("ws:cached-0", "Cached Fast Card").rev("rev-1");
    let _ = h.eval_one(cached_target.clone()).await;
    let _ = h.drain_verdict_keys();

    let batch_handle = h.spawn_eval(vec![
        eval_target("ws:slow-0", "[SLOW_BLOCKER] Slow Card").rev("rev-1"),
        cached_target,
    ]);
    tokio::time::timeout(Duration::from_secs(5), slow_started.notified())
        .await
        .unwrap();

    let mut arrived_before_slow = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while arrived_before_slow.is_empty() {
        let ev = tokio::time::timeout_at(deadline, h.rx.recv())
            .await
            .unwrap()
            .unwrap();
        if let CoreEvent::FilterVerdictsUpdated { verdicts, .. } = ev {
            arrived_before_slow.extend(verdicts.into_iter().map(|v| v.target_key));
        }
    }
    assert!(
        !batch_handle.is_finished()
            && !arrived_before_slow.contains(&"ws:slow-0".to_string())
            && arrived_before_slow.contains(&"ws:cached-0".to_string())
    );

    slow_release.notify_one();
    let keys: Vec<_> = batch_handle
        .await
        .unwrap()
        .items
        .iter()
        .map(|i| i.target_key.clone())
        .collect();
    assert_eq!(keys, vec!["ws:slow-0", "ws:cached-0"]);

    let slow_event = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(ev) = h.rx.recv().await {
            if let CoreEvent::FilterVerdictsUpdated { verdicts, .. } = ev {
                if verdicts.iter().any(|v| v.target_key == "ws:slow-0") {
                    return true;
                }
            }
        }
        false
    })
    .await
    .unwrap();
    assert!(slow_event);
}

#[tokio::test]
async fn streaming_evaluation_suppresses_writes_and_events_after_mid_batch_invalidation() {
    let (base_url, gate_started, gate_release) =
        start_gated_predict_server("/api/v1/filter/predict", "[HOLD]", 0.04).await;
    let mut h = FilterHarness::bridge(
        &format!("{base_url}/api/v1/filter/predict"),
        false,
        false,
        |c| {
            c.apply_to_library = true;
            c.apply_to_workshop = true;
        },
    );
    h.write_vpk("919191.vpk", "[HOLD] Local Mutable Addon V1", b"v1-bytes");
    let target_v1 =
        l4a_core::filter::build_addon_filter_target(&h.engine.scan().unwrap().addons[0]);

    for (automatic, target, case_id) in [
        (
            false,
            eval_target("ws:clear-victim", "[HOLD] Clear Victim").rev("rev-clear"),
            0,
        ),
        (true, target_v1.clone(), 1),
        (true, target_v1, 2),
    ] {
        if case_id == 2 {
            h.update_filter(|c| c.apply_to_library = true).await;
        }
        let _ = h.drain_verdict_keys();
        let eng = h.engine.clone();
        let handle = tokio::spawn(async move {
            if automatic {
                eng.evaluate_automatic_filter_items(vec![target])
                    .await
                    .unwrap()
            } else {
                eng.evaluate_filter_items(vec![target]).await.unwrap()
            }
        });
        tokio::time::timeout(Duration::from_secs(5), gate_started.notified())
            .await
            .unwrap();
        match case_id {
            0 => {
                let _ = h.engine.clear_filter_cache().unwrap();
            }
            1 => h.update_filter(|c| c.apply_to_library = false).await,
            _ => {
                h.write_vpk(
                    "919191.vpk",
                    "Local Mutable Addon V2 Changed On Disk",
                    b"v2-modified-bytes",
                );
                let _ = h.engine.scan().unwrap();
            }
        }
        let _ = h.drain_verdict_keys();
        gate_release.notify_one();
        let _ = handle.await.unwrap();
        assert!(h.drain_verdict_keys().is_empty());
        assert!(h
            .engine
            .snapshot()
            .unwrap()
            .cached_filter_verdicts
            .is_empty());
    }
}

#[tokio::test]
async fn local_stdio_worker_ping_lifecycle_and_config_switch() {
    let dir = tempdir().unwrap();
    let cmd_a = write_py_worker(
        dir.path(),
        "mock_l4f_a.py",
        ("MockL4F-A", "1.1.0", "CPUExecutionProvider"),
        "",
        r#"        p = 0.91 if "nsfw" in (req.get("title") or "").lower() else 0.04
        print(json.dumps({"id": req_id, "prob": p, "gore_prob": 0.01, "nsfw_prob": p}), flush=True)"#,
        None,
    );
    let cmd_b = write_py_worker(
        dir.path(),
        "mock_l4f_b.py",
        ("MockL4F-B", "2.0.0", "CUDAExecutionProvider"),
        "",
        r#"        print(json.dumps({"id": req_id, "prob": 0.03, "gore_prob": 0.01, "nsfw_prob": 0.02}), flush=True)"#,
        None,
    );

    let h = FilterHarness::new(true, |d, c| {
        c.enabled = true;
        c.local_command = cmd_a.clone();
        c.local_working_dir = Some(d.to_string_lossy().into_owned());
    });

    let ping_b = h
        .engine
        .test_local_filter_command(cmd_b.clone(), Some(h.path().to_string_lossy().into_owned()))
        .await
        .unwrap();
    assert_eq!(
        (
            ping_b.model_name.as_deref(),
            ping_b.model_version.as_deref(),
            ping_b.vision_provider.as_deref()
        ),
        (
            Some("MockL4F-B"),
            Some("2.0.0"),
            Some("CUDAExecutionProvider")
        )
    );
    assert_eq!(
        h.status().await.service_state,
        LocalFilterServiceState::Stopped
    );

    let started = h.engine.start_local_filter_service().await.unwrap();
    assert_eq!(
        (started.service_state, started.model_name.as_deref()),
        (LocalFilterServiceState::Running, Some("MockL4F-A"))
    );
    let pid_a = started.running_pid.expect("pid for worker A");

    let target = eval_target("ws:stdio-1", "NSFW Skin Pack")
        .desc("Clean description")
        .rev("r1");
    let v1 = h.eval_one(target.clone()).await;
    assert!(v1.flagged && v1.title_sensitive && !v1.description_sensitive);

    h.update_filter(|c| c.local_command = cmd_b).await;
    assert_eq!(
        h.status().await.service_state,
        LocalFilterServiceState::Stopped
    );

    let v2 = h.eval_one(target).await;
    assert!(!v2.flagged);
    let after_switch = h.status().await;
    assert_eq!(
        (
            after_switch.service_state,
            after_switch.model_name.as_deref()
        ),
        (LocalFilterServiceState::Running, Some("MockL4F-B"))
    );
    assert_ne!(after_switch.running_pid, Some(pid_a));

    let stopped = h.engine.stop_local_filter_service().await.unwrap();
    assert_eq!(
        (stopped.service_state, stopped.running_pid),
        (LocalFilterServiceState::Stopped, None)
    );
    h.engine.shutdown().await;
}

#[tokio::test]
async fn local_stdio_worker_crash_auto_recovery_and_noise_isolation() {
    let py = python_executable();
    let h = FilterHarness::new(true, |d, c| {
        let crash_marker = d.join("crashed_once.marker");
        c.enabled = true;
        c.local_command = write_py_worker(
            d,
            "flaky_l4f.py",
            ("FlakyMock", "1.0.0", "CPUExecutionProvider"),
            &format!(
                "import os\nMARKER = {:?}\nprint(\"non-json startup warning from third-party runtime\", flush=True)",
                crash_marker.to_string_lossy()
            ),
            r#"        if not os.path.exists(MARKER):
            with open(MARKER, "w") as f: f.write("1")
            sys.stderr.write("simulated sudden crash\n"); sys.stderr.flush()
            os._exit(1)
        print("stray warning line before json response", flush=True)
        print(json.dumps({"id": req_id, "prob": 0.88, "gore_prob": 0.02, "nsfw_prob": 0.88}), flush=True)"#,
            None,
        );
        c.auto_start_local_service = true;
        c.subdivide_modalities = false;
    });
    let worker_cmd = h.engine.config().filter.local_command;

    let first_pid = h
        .engine
        .start_local_filter_service()
        .await
        .unwrap()
        .running_pid
        .unwrap();
    let v = h
        .eval_one(
            eval_target("ws:crash-recover", "Crash Recovery Target")
                .rev("r1")
                .bypass(),
        )
        .await;
    assert!(v.flagged && (v.probabilities.prob - 0.88).abs() < 1e-4);

    let recovered = h.status().await;
    assert_eq!(recovered.service_state, LocalFilterServiceState::Running);
    assert_ne!(recovered.running_pid, Some(first_pid));

    h.update_filter(|c| c.local_command = format!("\"{py}\" -c \"import sys; sys.exit(1)\""))
        .await;
    assert!(matches!(
        h.eval(vec![eval_target("ws:broken-cmd", "Broken Command Target")
            .rev("r1")
            .bypass()])
            .await
            .items[0]
            .outcome,
        FilterTargetOutcome::Failed { .. }
    ));
    assert_eq!(
        h.status().await.service_state,
        LocalFilterServiceState::Error
    );

    h.update_filter(|c| c.local_command = worker_cmd).await;
    let cleared = h.status().await;
    assert!(
        cleared.service_state == LocalFilterServiceState::Stopped && cleared.last_error.is_none()
    );
    assert!(
        h.eval_one(
            eval_target("ws:fixed-cmd-immediate", "Immediate After Fix")
                .rev("r2")
                .bypass(),
        )
        .await
        .flagged
    );
    h.engine.shutdown().await;
}
