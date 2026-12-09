use axum::{
    extract::{ConnectInfo, Request},
    http::{header, StatusCode},
    middleware::{self, Next},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use l4a_protocol::WorkshopId;
use l4a_server::{
    build_router,
    config::{CatalogConfig, CatalogConfigStore},
    db::ServerRepo,
    upstream::MockWorkshopUpstream,
    ServerState,
};
use reqwest::{Client, Response};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use tokio::{net::TcpListener, task::JoinHandle};
use url::Url;

const ORIGIN: &str = "https://catalog.example.test:8443";
const RESOURCE: &str = "https://catalog.example.test:8443/mcp";
const REDIRECT: &str = "http://127.0.0.1:51687/callback";
const VERIFIER: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
const SECRET: &str = "dedicated-test-token";

struct Fixture {
    client: Client,
    base: String,
    task: JoinHandle<()>,
    peers: Arc<Mutex<Vec<SocketAddr>>>,
    upstream: Arc<MockWorkshopUpstream>,
    repo: Arc<ServerRepo>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Fixture {
    async fn start(enabled: bool, public: bool) -> Self {
        Self::start_with_proxy(enabled, public, false).await
    }

    async fn start_with_proxy(enabled: bool, public: bool, trust_proxy: bool) -> Self {
        let proxies = if trust_proxy {
            r#"["127.0.0.1"]"#
        } else {
            "[]"
        };
        let token_hash = hex::encode(Sha256::digest(SECRET));
        let config: CatalogConfig = toml::from_str(&format!(
            r#"
            [mcp]
            enabled = {enabled}
            origin = "{ORIGIN}"
            trusted_proxy_ips = {proxies}
            [mcp.public]
            enabled = {public}
            max_results = 1
            quotas = [{{window_secs = 60, limit = 2}}, {{window_secs = 300, limit = 3}}]
            [mcp.clients.test]
            redirect_uris = ["http://127.0.0.1/callback"]
            [mcp.tokens.test]
            token_sha256 = "{token_hash}"
            allow_images = true
            allow_hybrid = true
            quotas = [{{window_secs = 60, limit = 1}}]
        "#
        ))
        .unwrap();
        let upstream = Arc::new(MockWorkshopUpstream::new());
        let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
        let record = serde_json::from_value(json!({
            "workshopId":"5123456","title":"Catalog fixture","status":"active","source":"steam_kit",
            "previewUrl":"https://invalid.example/private","fileUrl":"https://invalid.example/file",
            "fetchedAt":"2026-01-01T00:00:00Z"
        }))
        .unwrap();
        repo.upsert_item(&record, false, true).unwrap();
        let peers = Arc::new(Mutex::new(Vec::new()));
        let observed = Arc::clone(&peers);
        let router = build_router(ServerState::with_components(
            Arc::new(CatalogConfigStore::new(None, config)),
            Arc::clone(&repo),
            upstream.clone(),
        ))
        .layer(middleware::from_fn(
            move |ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request, next: Next| {
                let observed = Arc::clone(&observed);
                async move {
                    observed.lock().unwrap().push(peer);
                    next.run(request).await
                }
            },
        ));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        Self {
            client,
            base,
            task,
            peers,
            upstream,
            repo,
        }
    }

    async fn consent(&self, redirect: &str) -> Response {
        self.consent_with_state(redirect, "fixture", None).await
    }

    async fn consent_with_state(
        &self,
        redirect: &str,
        state: &str,
        forwarded: Option<&str>,
    ) -> Response {
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER));
        let mut request = self
            .client
            .get(format!("{}/mcp/oauth/authorize", self.base))
            .query(&[
                ("response_type", "code"),
                ("client_id", "test"),
                ("redirect_uri", redirect),
                ("resource", RESOURCE),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
                ("state", state),
            ]);
        if let Some(forwarded) = forwarded {
            request = request.header("X-Forwarded-For", forwarded);
        }
        request.send().await.unwrap()
    }

    async fn approve(&self, action: &str) -> Response {
        let response = self.consent(REDIRECT).await;
        assert_eq!(response.status(), StatusCode::OK);
        let cookie = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let html = response.text().await.unwrap();
        let form_id = html
            .split("name=\"form_id\" value=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        self.client
            .post(format!("{}/mcp/oauth/authorize", self.base))
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, ORIGIN)
            .form(&[("form_id", form_id), ("action", action), ("token", SECRET)])
            .send()
            .await
            .unwrap()
    }

    async fn authorize(&self, action: &str) -> String {
        let response = self.approve(action).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(!response.headers().contains_key(header::LOCATION));
        let html = response.text().await.unwrap();
        let href = html
            .split("id=\"callback\" href=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        let callback = Url::parse(&href.replace("&amp;", "&")).unwrap();
        let mut params: std::collections::HashMap<_, _> =
            callback.query_pairs().into_owned().collect();
        assert_eq!(params["state"], "fixture");
        assert_eq!(params["iss"], ORIGIN);
        params.remove("code").unwrap()
    }

    async fn token(&self, form: &[(&str, &str)]) -> Response {
        let mut params = vec![("client_id", "test"), ("resource", RESOURCE)];
        params.extend_from_slice(form);
        self.client
            .post(format!("{}/mcp/oauth/token", self.base))
            .form(&params)
            .send()
            .await
            .unwrap()
    }

    async fn exchange(&self, code: &str, verifier: &str) -> Response {
        self.token(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", REDIRECT),
        ])
        .await
    }

    async fn grant(&self, action: &str) -> Value {
        let code = self.authorize(action).await;
        let response = self.exchange(&code, VERIFIER).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        response.json().await.unwrap()
    }

    async fn rpc(
        &self,
        token: Option<&str>,
        method: &str,
        params: Value,
        modern: bool,
    ) -> Response {
        let mut request = self
            .client
            .post(format!("{}/mcp", self.base))
            .header(header::HOST, "catalog.example.test:8443")
            .header(header::ACCEPT, "application/json, text/event-stream");
        let mut params = params;
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if modern {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientInfo": {"name":"fixture","version":"1"},
                "io.modelcontextprotocol/clientCapabilities": {}
            });
            request = request
                .header("MCP-Protocol-Version", "2026-07-28")
                .header("Mcp-Method", method);
            if let Some(name) = params["name"].as_str() {
                request = request.header("Mcp-Name", name);
            }
        }
        request
            .json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .send()
            .await
            .unwrap()
    }

    async fn tool(&self, access: &Value, name: &str, args: Value) -> Value {
        let response = self
            .rpc(
                access["access_token"].as_str(),
                "tools/call",
                json!({"name":name,"arguments":args}),
                true,
            )
            .await;
        let status = response.status();
        let body = response.text().await.unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        serde_json::from_str(&body).unwrap()
    }
}

#[tokio::test]
async fn mcp_requires_oauth_and_discovers_both_protocols_on_one_connection() {
    let fixture = Fixture::start(true, true).await;
    let response = fixture.rpc(None, "tools/list", json!({}), false).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(response.headers()[header::WWW_AUTHENTICATE]
        .to_str()
        .unwrap()
        .contains("/.well-known/oauth-protected-resource/mcp"));
    response.bytes().await.unwrap();

    let metadata: Value = fixture
        .client
        .get(format!(
            "{}/.well-known/oauth-protected-resource/mcp",
            fixture.base
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(metadata["resource"], RESOURCE);
    assert_eq!(metadata["authorization_servers"][0], ORIGIN);
    let rejected = fixture.consent("http://127.0.0.1:123/wrong").await;
    assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
    assert!(!rejected.headers().contains_key(header::LOCATION));
    rejected.bytes().await.unwrap();

    let public = fixture.grant("public").await;
    let dedicated = fixture.grant("token").await;
    let legacy = fixture.rpc(public["access_token"].as_str(), "initialize", json!({
        "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}
    }), false).await;
    assert_eq!(legacy.status(), StatusCode::OK);
    assert!(!legacy.headers().contains_key("Mcp-Session-Id"));
    assert_eq!(
        legacy.json::<Value>().await.unwrap()["result"]["protocolVersion"],
        "2025-11-25"
    );
    let discovery = fixture
        .rpc(
            public["access_token"].as_str(),
            "server/discover",
            json!({}),
            true,
        )
        .await;
    assert_eq!(discovery.status(), StatusCode::OK);
    assert!(
        discovery.json::<Value>().await.unwrap()["result"]["capabilities"]["tools"].is_object()
    );
    for (token, count, modern) in [
        (&public, 2, false),
        (&dedicated, 3, true),
        (&public, 2, true),
    ] {
        let response = fixture
            .rpc(
                token["access_token"].as_str(),
                "tools/list",
                json!({}),
                modern,
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            response.json::<Value>().await.unwrap()["result"]["tools"]
                .as_array()
                .unwrap()
                .len(),
            count
        );
    }
    let peers = fixture.peers.lock().unwrap();
    assert_eq!(
        peers[peers.len() - 3..]
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        1
    );
}

#[tokio::test]
async fn public_quota_follows_grant_across_refresh_and_keeps_search_local() {
    let fixture = Fixture::start(true, true).await;
    let public = fixture.grant("public").await;
    let denied = fixture
        .tool(
            &public,
            "catalog_get_image",
            json!({"workshopId":"5123456"}),
        )
        .await;
    assert_eq!(denied["error"]["code"], -32602);
    let result = fixture
        .tool(
            &public,
            "catalog_search",
            json!({"query":"#5123456","pageSize":100}),
        )
        .await;
    assert_eq!(result["result"]["structuredContent"]["pageSize"], 1);
    assert_eq!(result["result"]["structuredContent"]["mode"], "local");
    assert_eq!(
        result["result"]["structuredContent"]["items"][0]["workshopId"],
        "5123456"
    );
    assert!(result["result"]["structuredContent"]["items"][0]
        .get("fileUrl")
        .is_none());

    let refresh = public["refresh_token"].as_str().unwrap();
    let renewed: Value = fixture
        .token(&[("grant_type", "refresh_token"), ("refresh_token", refresh)])
        .await
        .json()
        .await
        .unwrap();
    let result = fixture
        .tool(
            &renewed,
            "catalog_search",
            json!({"query":"https://steamcommunity.com/sharedfiles/filedetails/?id=999999"}),
        )
        .await;
    assert_eq!(result["result"]["structuredContent"]["total"], 0);
    let limit = fixture
        .tool(
            &renewed,
            "catalog_get_item",
            json!({"workshopId":"5123456"}),
        )
        .await;
    assert_eq!(
        limit["result"]["structuredContent"]["code"],
        "rate_limit_exceeded"
    );
    assert!(
        limit["result"]["structuredContent"]["retryAfterSeconds"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(fixture.upstream.recorded_searches().is_empty());
    assert_eq!(fixture.upstream.fetch_count(WorkshopId(999999)), 0);
    let another = fixture.grant("public").await;
    assert_eq!(
        fixture
            .tool(
                &another,
                "catalog_get_item",
                json!({"workshopId":"5123456"})
            )
            .await["result"]["structuredContent"]["workshopId"],
        "5123456"
    );
    assert_eq!(
        fixture
            .token(&[("grant_type", "refresh_token"), ("refresh_token", refresh)])
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        fixture
            .rpc(
                renewed["access_token"].as_str(),
                "tools/list",
                json!({}),
                true
            )
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn disabled_public_blocks_authorization_and_dedicated_grants_share_atomic_quota() {
    let disabled = Fixture::start(false, false).await;
    assert_eq!(
        disabled
            .rpc(None, "tools/list", json!({}), false)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let fixture = Fixture::start(true, false).await;
    assert_eq!(
        fixture.approve("public").await.status(),
        StatusCode::FORBIDDEN
    );
    let code = fixture.authorize("token").await;
    assert_eq!(
        fixture.exchange(&code, &"x".repeat(43)).await.status(),
        StatusCode::BAD_REQUEST
    );
    let token: Value = fixture
        .exchange(&code, VERIFIER)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(
        fixture.exchange(&code, VERIFIER).await.status(),
        StatusCode::BAD_REQUEST
    );
    let another = fixture.grant("token").await;
    let (first, second) = tokio::join!(
        fixture.tool(&token, "catalog_get_item", json!({"workshopId":"999999"})),
        fixture.tool(&another, "catalog_get_item", json!({"workshopId":"999999"})),
    );
    let codes = [first, second].map(|response| {
        response["result"]["structuredContent"]["code"]
            .as_str()
            .unwrap()
            .to_owned()
    });
    assert!(
        codes.contains(&"rate_limit_exceeded".to_owned()),
        "{codes:?}"
    );
    assert!(codes.contains(&"not_found".to_owned()), "{codes:?}");
    assert_eq!(fixture.upstream.fetch_count(WorkshopId(999999)), 1);
}

#[tokio::test]
async fn consent_query_size_and_pending_count_are_bounded() {
    let fixture = Fixture::start(true, false).await;
    let oversized = fixture
        .consent_with_state(REDIRECT, &"x".repeat(4096), None)
        .await;
    assert_eq!(oversized.status(), StatusCode::URI_TOO_LONG);

    let fixture = Fixture::start_with_proxy(true, false, true).await;
    for index in 0..1023 {
        let source = format!("198.51.100.{}", 1 + index / 16);
        let response = fixture
            .consent_with_state(REDIRECT, "fixture", Some(&source))
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        response.bytes().await.unwrap();
    }
    // Cancelling the last admitted form frees its slot.
    let cancelled = fixture.approve("deny").await;
    assert_eq!(cancelled.status(), StatusCode::OK);
    assert!(cancelled
        .text()
        .await
        .unwrap()
        .contains("error=access_denied"));
    assert_eq!(fixture.consent(REDIRECT).await.status(), StatusCode::OK);

    let rejected = fixture.consent(REDIRECT).await;
    assert_eq!(rejected.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(rejected.headers().contains_key(header::RETRY_AFTER));
}

#[tokio::test]
async fn steam_ranking_sorts_do_not_return_local_subscription_order() {
    let fixture = Fixture::start(true, true).await;
    let public = fixture.grant("public").await;
    for sort in ["trend", "toprated"] {
        let result = fixture
            .tool(&public, "catalog_search", json!({"sort":sort}))
            .await;
        assert_eq!(
            result["result"]["structuredContent"]["code"],
            "sort_unavailable"
        );
    }
    let local = fixture
        .tool(&public, "catalog_search", json!({"sort":"subscriptions"}))
        .await;
    assert_eq!(
        local["result"]["structuredContent"]["items"][0]["workshopId"],
        "5123456"
    );
    assert!(fixture.upstream.recorded_searches().is_empty());

    let dedicated = fixture.grant("token").await;
    fixture.upstream.set_fail_searches(true);
    let fallback = fixture
        .tool(&dedicated, "catalog_search", json!({"sort":"trend"}))
        .await;
    assert_eq!(
        fallback["result"]["structuredContent"]["code"],
        "sort_unavailable"
    );
    assert!(!fixture.upstream.recorded_searches().is_empty());

    let fixture = Fixture::start(true, false).await;
    let dedicated = fixture.grant("token").await;
    let empty = fixture
        .tool(
            &dedicated,
            "catalog_search",
            json!({"sort":"trend","query":"no Workshop match for this test query"}),
        )
        .await;
    assert_eq!(empty["result"]["structuredContent"]["total"], 0);
    assert_eq!(empty["result"]["structuredContent"]["mode"], "hybrid");
}

#[tokio::test]
async fn one_peer_cannot_fill_the_pool_or_spoof_its_source() {
    let fixture = Fixture::start(true, false).await;
    for index in 1..=16 {
        let spoof = format!("198.51.100.{index}");
        let response = fixture
            .consent_with_state(REDIRECT, "fixture", Some(&spoof))
            .await;
        assert_eq!(response.status(), StatusCode::OK);
    }
    assert_eq!(
        fixture.consent(REDIRECT).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );

    let fixture = Fixture::start_with_proxy(true, false, true).await;
    // Approving a form transfers its slot to the code until exchange.
    let code = fixture.authorize("token").await;
    for _ in 0..15 {
        assert_eq!(fixture.consent(REDIRECT).await.status(), StatusCode::OK);
    }
    for index in 1..=16 {
        let spoofed_chain = format!("198.51.100.{index}, 127.0.0.2");
        assert_eq!(
            fixture
                .consent_with_state(REDIRECT, "fixture", Some(&spoofed_chain))
                .await
                .status(),
            StatusCode::OK
        );
    }
    assert_eq!(
        fixture
            .consent_with_state(REDIRECT, "fixture", Some("198.51.100.17, 127.0.0.2"))
            .await
            .status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        fixture
            .consent_with_state(REDIRECT, "fixture", Some("malformed"))
            .await
            .status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        fixture.exchange(&code, VERIFIER).await.status(),
        StatusCode::OK
    );
    assert_eq!(fixture.consent(REDIRECT).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn rapid_refresh_retries_do_not_issue_tokens_or_consume_the_current_refresh_token() {
    let fixture = Fixture::start(true, false).await;
    let grant = fixture.grant("token").await;
    let refreshed: Value = fixture
        .token(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", grant["refresh_token"].as_str().unwrap()),
        ])
        .await
        .json()
        .await
        .unwrap();
    let current = refreshed["refresh_token"].as_str().unwrap();
    for _ in 0..3 {
        let response = fixture
            .token(&[("grant_type", "refresh_token"), ("refresh_token", current)])
            .await;
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(response.headers().contains_key(header::RETRY_AFTER));
    }
    for access in [&grant["access_token"], &refreshed["access_token"]] {
        assert_eq!(
            fixture
                .rpc(access.as_str(), "tools/list", json!({}), true)
                .await
                .status(),
            StatusCode::OK
        );
    }
}

#[tokio::test]
async fn invalid_dedicated_token_renders_retryable_consent_page_with_strict_csp() {
    let fixture = Fixture::start(true, true).await;
    let consent = fixture.consent(REDIRECT).await;
    assert_eq!(consent.status(), StatusCode::OK);
    let consent_csp = consent.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(consent_csp.contains("default-src 'none'"));
    assert!(consent_csp.contains("style-src 'sha256-"));
    assert!(consent_csp.contains("form-action 'self'"));
    let cookie = consent.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let html = consent.text().await.unwrap();
    let form_id = html
        .split("name=\"form_id\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_owned();

    let wrong = fixture
        .client
        .post(format!("{}/mcp/oauth/authorize", fixture.base))
        .header(header::COOKIE, &cookie)
        .header(header::ORIGIN, ORIGIN)
        .form(&[
            ("form_id", form_id.as_str()),
            ("action", "token"),
            ("token", "wrong-secret"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        wrong.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap(),
        consent_csp
    );
    let retry_html = wrong.text().await.unwrap();
    assert!(retry_html.contains("role=\"alert\""));
    assert!(!retry_html.contains("wrong-secret"));
    assert!(retry_html.contains(&format!("name=\"form_id\" value=\"{form_id}\"")));

    let retry = fixture
        .client
        .post(format!("{}/mcp/oauth/authorize", fixture.base))
        .header(header::COOKIE, &cookie)
        .header(header::ORIGIN, ORIGIN)
        .form(&[
            ("form_id", form_id.as_str()),
            ("action", "token"),
            ("token", SECRET),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(retry.status(), StatusCode::OK);
    let callback_csp = retry.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(callback_csp.contains("default-src 'none'"));
    assert!(callback_csp.contains("style-src 'sha256-"));
    assert!(callback_csp.contains("form-action 'none'"));
    let callback_html = retry.text().await.unwrap();
    let href = callback_html
        .split("id=\"callback\" href=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let callback = Url::parse(&href.replace("&amp;", "&")).unwrap();
    let code = callback
        .query_pairs()
        .find_map(|(k, v)| (k == "code").then(|| v.into_owned()))
        .unwrap();
    assert_eq!(
        fixture.exchange(&code, VERIFIER).await.status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn repeated_invalid_dedicated_token_attempts_invalidate_the_pending_form() {
    let fixture = Fixture::start(true, false).await;
    let consent = fixture.consent(REDIRECT).await;
    assert_eq!(consent.status(), StatusCode::OK);
    let cookie = consent.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let html = consent.text().await.unwrap();
    let form_id = html
        .split("name=\"form_id\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_owned();

    for attempt in 1..=5 {
        let response = fixture
            .client
            .post(format!("{}/mcp/oauth/authorize", fixture.base))
            .header(header::COOKIE, &cookie)
            .header(header::ORIGIN, ORIGIN)
            .form(&[
                ("form_id", form_id.as_str()),
                ("action", "token"),
                ("token", "wrong-secret"),
            ])
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let body = response.text().await.unwrap();
        if attempt < 5 {
            assert!(body.contains(&format!("name=\"form_id\" value=\"{form_id}\"")));
        } else {
            assert!(!body.contains(&format!("name=\"form_id\" value=\"{form_id}\"")));
            assert!(body.contains("access_denied"));
        }
    }

    let after = fixture
        .client
        .post(format!("{}/mcp/oauth/authorize", fixture.base))
        .header(header::COOKIE, &cookie)
        .header(header::ORIGIN, ORIGIN)
        .form(&[
            ("form_id", form_id.as_str()),
            ("action", "token"),
            ("token", SECRET),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(after.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn malformed_token_form_returns_oauth_invalid_request_json() {
    let fixture = Fixture::start(true, false).await;
    let response = fixture
        .client
        .post(format!("{}/mcp/oauth/token", fixture.base))
        .form(&[("grant_type", "authorization_code"), ("client_id", "test")])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"], "invalid_request");
}

#[tokio::test]
async fn mcp_rejects_disallowed_loopback_hosts() {
    let fixture = Fixture::start(true, true).await;
    let public = fixture.grant("public").await;
    let token = public["access_token"].as_str().unwrap();
    for host in ["localhost", "127.0.0.1:8787", "[::1]:8787", "evil.example"] {
        let response = fixture
            .client
            .post(format!("{}/mcp", fixture.base))
            .header(header::HOST, host)
            .header(header::ACCEPT, "application/json, text/event-stream")
            .bearer_auth(token)
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::FORBIDDEN,
            "Host {host} should be rejected"
        );
    }
}

#[tokio::test]
async fn malformed_consent_post_returns_hardened_html_error() {
    let fixture = Fixture::start(true, false).await;
    let response = fixture
        .client
        .post(format!("{}/mcp/oauth/authorize", fixture.base))
        .header(header::ORIGIN, ORIGIN)
        .form(&[("action", "token")])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(
        response.headers()[header::X_CONTENT_TYPE_OPTIONS],
        "nosniff"
    );
    let csp = response.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap();
    assert!(csp.contains("default-src 'none'"));
    assert!(csp.contains("form-action 'none'"));
    let body = response.text().await.unwrap();
    assert!(body.contains("invalid_request"));
    assert!(!body.contains("missing field"));
}

#[tokio::test]
async fn failed_dedicated_token_attempts_are_rate_limited_per_source() {
    let fixture = Fixture::start(true, false).await;
    for _ in 0..4 {
        let consent = fixture.consent(REDIRECT).await;
        assert_eq!(consent.status(), StatusCode::OK);
        let cookie = consent.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let html = consent.text().await.unwrap();
        let form_id = html
            .split("name=\"form_id\" value=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_owned();
        for _ in 0..5 {
            let response = fixture
                .client
                .post(format!("{}/mcp/oauth/authorize", fixture.base))
                .header(header::COOKIE, &cookie)
                .header(header::ORIGIN, ORIGIN)
                .form(&[
                    ("form_id", form_id.as_str()),
                    ("action", "token"),
                    ("token", "wrong-secret"),
                ])
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
        }
    }

    // After 20 failed guesses from the same source IP, even a fresh form is throttled.
    let consent = fixture.consent(REDIRECT).await;
    assert_eq!(consent.status(), StatusCode::OK);
    let cookie = consent.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let html = consent.text().await.unwrap();
    let form_id = html
        .split("name=\"form_id\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_owned();
    let throttled = fixture
        .client
        .post(format!("{}/mcp/oauth/authorize", fixture.base))
        .header(header::COOKIE, &cookie)
        .header(header::ORIGIN, ORIGIN)
        .form(&[
            ("form_id", form_id.as_str()),
            ("action", "token"),
            ("token", SECRET),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(throttled.headers().contains_key(header::RETRY_AFTER));
}

#[tokio::test]
async fn exact_id_search_works_with_steam_sorts_and_image_tool_reports_preview_counts() {
    let fixture = Fixture::start(true, true).await;
    let approved_preview = serde_json::from_value(json!({
        "workshopId":"5123457","title":"Preview fixture","status":"active","source":"steam_kit",
        "previewUrl":"https://images.steamusercontent.com/ugc/12345/ABC/",
        "fileUrl":"https://invalid.example/file",
        "fetchedAt":"2026-01-01T00:00:00Z"
    }))
    .unwrap();
    fixture
        .repo
        .upsert_item(&approved_preview, false, true)
        .unwrap();

    let public = fixture.grant("public").await;
    let exact_trend = fixture
        .tool(
            &public,
            "catalog_search",
            json!({"query":"#5123456","sort":"trend"}),
        )
        .await;
    assert_eq!(
        exact_trend["result"]["structuredContent"]["items"][0]["workshopId"],
        "5123456"
    );
    let public_detail = fixture
        .tool(&public, "catalog_get_item", json!({"workshopId":"5123457"}))
        .await;
    assert!(public_detail["result"]["structuredContent"]
        .get("previewCount")
        .is_none());

    let dedicated = fixture.grant("token").await;
    let dedicated_detail = fixture
        .tool(
            &dedicated,
            "catalog_get_item",
            json!({"workshopId":"5123457"}),
        )
        .await;
    assert_eq!(
        dedicated_detail["result"]["structuredContent"]["previewCount"],
        1
    );

    // Invalid image arguments fail before consuming quota.
    let fixture = Fixture::start(true, false).await;
    let dedicated = fixture.grant("token").await;
    let bad_index = fixture
        .tool(
            &dedicated,
            "catalog_get_image",
            json!({"workshopId":"5123456","imageIndex":16}),
        )
        .await;
    assert_eq!(
        bad_index["result"]["structuredContent"]["code"],
        "invalid_arguments"
    );
    let no_approved = fixture
        .tool(
            &dedicated,
            "catalog_get_image",
            json!({"workshopId":"5123456","imageIndex":0}),
        )
        .await;
    assert_eq!(
        no_approved["result"]["structuredContent"]["code"],
        "image_not_found"
    );

    let fixture = Fixture::start(true, false).await;
    let dedicated = fixture.grant("token").await;
    let missing = fixture
        .tool(
            &dedicated,
            "catalog_get_image",
            json!({"workshopId":"9999999","imageIndex":0}),
        )
        .await;
    assert_eq!(missing["result"]["structuredContent"]["code"], "not_found");
}
