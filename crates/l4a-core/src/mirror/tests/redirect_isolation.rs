use super::support::{
    distinct_serving_conns, rule_with, send_get, settle_keep_alive_pool, start_keep_alive_server,
    start_self_signed_tls_server, test_router, RecordedRequest,
};
use crate::mirror::{MirrorRouter, RedirectSendError};
use reqwest::StatusCode;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct TlsIsolationFixture {
    router: MirrorRouter,
    server_a_log: Arc<Mutex<Vec<RecordedRequest>>>,
    server_b_log: Arc<Mutex<Vec<RecordedRequest>>>,
}

async fn setup_tls_isolation_fixture() -> TlsIsolationFixture {
    let (server_b_url, server_b_log) =
        start_self_signed_tls_server(|_| ("200 OK".into(), String::new(), "secret-b".into())).await;

    let server_b_redirect = format!("Location: {server_b_url}/secret\r\n");
    let (server_a_url, server_a_log) = start_self_signed_tls_server(move |req| {
        if req.path == "/cross" {
            ("302 Found".into(), server_b_redirect.clone(), String::new())
        } else {
            ("200 OK".into(), String::new(), "ok-a".into())
        }
    })
    .await;
    let target_a = server_a_url.strip_prefix("https://").unwrap();

    let mut insecure_rule = rule_with("mirror.insecure.test", target_a);
    insecure_rule.insecure_tls = true;
    insecure_rule.keep_host = true;

    TlsIsolationFixture {
        router: test_router(vec![
            insecure_rule,
            rule_with("mirror.strict.test", target_a),
        ]),
        server_a_log,
        server_b_log,
    }
}

#[tokio::test]
async fn real_tls_isolates_verified_and_insecure_pools() {
    let fixture = setup_tls_isolation_fixture().await;

    let strict_err = send_get(&fixture.router, "https://mirror.strict.test/ok").await;
    assert!(
        matches!(strict_err, Err(RedirectSendError::Request(_))),
        "strict route must reject self-signed TLS cert, got {strict_err:?}"
    );

    for path in ["/ok", "/ok2"] {
        let res = send_get(
            &fixture.router,
            &format!("https://mirror.insecure.test{path}"),
        )
        .await
        .expect("insecure mirror route should succeed when https_only=false");
        assert_eq!(res.response.text().await.unwrap(), "ok-a");
        settle_keep_alive_pool().await;
    }
    assert_eq!(distinct_serving_conns(&fixture.server_a_log), 1);

    fixture.router.set_https_only(true);
    let upgraded_err = send_get(&fixture.router, "https://mirror.insecure.test/ok").await;
    assert!(
        matches!(upgraded_err, Err(RedirectSendError::Request(_))),
        "enabling https_only must disable insecure-tls and fail self-signed TLS, got {upgraded_err:?}"
    );
}

#[tokio::test]
async fn real_tls_blocks_cross_origin_insecure_leak() {
    let fixture = setup_tls_isolation_fixture().await;

    let cross_err = send_get(&fixture.router, "https://mirror.insecure.test/cross").await;
    assert!(
        matches!(cross_err, Err(RedirectSendError::Request(_))),
        "cross-origin redirect from insecure mirror must use verified client and fail self-signed TLS, got {cross_err:?}"
    );
    assert_eq!(fixture.server_b_log.lock().unwrap().len(), 0);

    let (raw_req, _) = fixture
        .router
        .request_with_insecure_mirror_redirects(
            reqwest::Method::GET,
            "https://mirror.insecure.test/cross",
            Some(Duration::from_secs(5)),
            false,
        )
        .unwrap();
    let raw_resp = raw_req.send().await.unwrap();
    assert_eq!(raw_resp.status(), StatusCode::FOUND);
    assert_eq!(fixture.server_b_log.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn redirects_preserve_mirror_headers_same_origin_and_strip_cross_origin_without_pool_leak() {
    let (origin_b_url, origin_b_log) =
        start_keep_alive_server(|_| ("200 OK".into(), String::new(), "from-b".into())).await;
    let redirect_to_b = format!("Location: {origin_b_url}/final\r\n");

    let (origin_a_url, origin_a_log) =
        start_keep_alive_server(move |req| match req.path.as_str() {
            "/same-hop" => (
                "302 Found".into(),
                "Location: /same-final\r\n".into(),
                String::new(),
            ),
            "/cross-hop" => ("302 Found".into(), redirect_to_b.clone(), String::new()),
            _ => ("200 OK".into(), String::new(), "from-a".into()),
        })
        .await;
    let target_a = origin_a_url.strip_prefix("http://").unwrap();

    let mut rule = rule_with("mirrored.example.test", target_a);
    rule.keep_host = true;
    rule.headers = Some(HashMap::from([(
        "X-Mirror-Secret".to_string(),
        "top-secret".to_string(),
    )]));
    let router = test_router(vec![rule]);

    for (url, expected) in [
        ("http://mirrored.example.test/same-hop", "from-a"),
        ("http://mirrored.example.test/cross-hop", "from-b"),
        (&format!("{origin_a_url}/plain"), "from-a"),
    ] {
        let res = send_get(&router, url).await.unwrap();
        assert_eq!(res.response.text().await.unwrap(), expected);
        settle_keep_alive_pool().await;
    }

    let a_entries = origin_a_log.lock().unwrap();
    assert_eq!(a_entries.len(), 4);
    assert_eq!(
        a_entries[1].headers.get("host").map(String::as_str),
        Some("mirrored.example.test")
    );
    assert_eq!(
        a_entries[1]
            .headers
            .get("x-mirror-secret")
            .map(String::as_str),
        Some("top-secret")
    );
    assert_eq!(a_entries[3].path, "/plain");
    assert_eq!(a_entries[3].headers.get("x-mirror-secret"), None);
    assert_ne!(
        a_entries[3].headers.get("host").map(String::as_str),
        Some("mirrored.example.test")
    );
    drop(a_entries);
    assert_eq!(distinct_serving_conns(&origin_a_log), 1);

    let b_entries = origin_b_log.lock().unwrap();
    assert_eq!(b_entries.len(), 1);
    assert_eq!(b_entries[0].headers.get("x-mirror-secret"), None);
    assert_ne!(
        b_entries[0].headers.get("host").map(String::as_str),
        Some("mirrored.example.test")
    );
}
