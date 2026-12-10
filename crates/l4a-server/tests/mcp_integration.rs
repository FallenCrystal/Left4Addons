use axum::{
    extract::{ConnectInfo, Request},
    http::{header, StatusCode},
    middleware::{self, Next},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use l4a_protocol::{WorkshopFetchOutcome, WorkshopId};
use l4a_server::{
    build_router,
    config::{CatalogConfig, CatalogConfigStore},
    db::ServerRepo,
    upstream::{
        MockWorkshopUpstream, SteamSearchRequest, WorkshopQueryPage, MATCHING_FILE_TYPE_ITEMS,
        QUERY_TYPE_RANKED_BY_TREND, QUERY_TYPE_RANKED_BY_VOTE,
    },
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
const FIXTURE_ADMIN: &str = "fixture-admin-password";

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
            [admin]
            password = "{FIXTURE_ADMIN}"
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
async fn oauth_client_can_initialize_and_list_tools_with_mcp_2025_06_18() {
    let fixture = Fixture::start(true, true).await;
    let grant = fixture.grant("public").await;
    let access = grant["access_token"].as_str().unwrap();
    let version = "2025-06-18";
    let initialized = fixture
        .rpc(
            Some(access),
            "initialize",
            json!({
                "protocolVersion": version,
                "capabilities": {},
                "clientInfo": {"name": "fixture", "version": "1"}
            }),
            false,
        )
        .await;
    assert_eq!(initialized.status(), StatusCode::OK);
    assert_eq!(
        initialized.json::<Value>().await.unwrap()["result"]["protocolVersion"],
        version
    );

    let tools = fixture
        .client
        .post(format!("{}/mcp", fixture.base))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header("MCP-Protocol-Version", version)
        .bearer_auth(access)
        .json(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(tools.status(), StatusCode::OK);
    assert_eq!(
        tools.json::<Value>().await.unwrap()["result"]["tools"]
            .as_array()
            .unwrap()
            .len(),
        2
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
async fn empty_steam_rankings_exclude_local_matches() {
    for (sort, query_type) in [
        ("trend", QUERY_TYPE_RANKED_BY_TREND),
        ("toprated", QUERY_TYPE_RANKED_BY_VOTE),
    ] {
        let fixture = Fixture::start(true, false).await;
        let dedicated = fixture.grant("token").await;
        let ranked = fixture
            .tool(
                &dedicated,
                "catalog_search",
                json!({"query":"Catalog fixture","sort":sort}),
            )
            .await;
        let result = &ranked["result"]["structuredContent"];
        assert_eq!(result["items"], json!([]), "{sort}: {ranked}");
        assert_eq!(result["total"], 0, "{sort}: {ranked}");
        assert_eq!(result["hasMore"], false, "{sort}: {ranked}");
        assert_eq!(result["mode"], "hybrid", "{sort}: {ranked}");
        let requests = fixture.upstream.recorded_searches();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].query_type, query_type);
    }
}

#[tokio::test]
async fn steam_ranked_keyword_pages_exclude_local_only_matches() {
    for (sort, query_type, days) in [
        ("trend", QUERY_TYPE_RANKED_BY_TREND, Some(7)),
        ("toprated", QUERY_TYPE_RANKED_BY_VOTE, None),
    ] {
        let fixture = Fixture::start(true, false).await;
        let item = serde_json::from_value(json!({
            "workshopId":"5123457","title":"Steam fixture","status":"active",
            "source":"steam_kit","fetchedAt":"2026-01-01T00:00:00Z"
        }))
        .unwrap();
        fixture.upstream.insert_search_page(
            SteamSearchRequest {
                query_type,
                file_type: MATCHING_FILE_TYPE_ITEMS,
                page: 1,
                num_per_page: 1,
                search_text: Some("fixture".to_owned()),
                required_tags: vec![],
                language: 0,
                days,
                search_text_target: None,
            },
            WorkshopQueryPage {
                total: 1,
                next_cursor: None,
                outcomes: vec![WorkshopFetchOutcome::Found { item }.into()],
            },
        );

        let dedicated = fixture.grant("token").await;
        let ranked = fixture
            .tool(
                &dedicated,
                "catalog_search",
                json!({"query":"fixture","sort":sort,"page":2,"pageSize":1}),
            )
            .await;
        let result = &ranked["result"]["structuredContent"];
        assert_eq!(result["items"], json!([]), "{sort}: {ranked}");
        assert_eq!(result["total"], 1, "{sort}: {ranked}");
        assert_eq!(result["hasMore"], false, "{sort}: {ranked}");
        assert_eq!(result["mode"], "hybrid", "{sort}: {ranked}");

        let http: Value = fixture
            .client
            .get(format!("{}/api/v1/items/search", fixture.base))
            .query(&[
                ("q", "fixture"),
                ("sort", sort),
                ("page", "2"),
                ("pageSize", "1"),
            ])
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(http["total"], 2, "{sort}: {http}");
        assert_eq!(http["items"][0]["workshopId"], "5123456", "{sort}: {http}");
    }
}

#[tokio::test]
async fn parallel_first_time_consent_forms_keep_independent_browser_bindings() {
    let fixture = Fixture::start(true, true).await;
    let (first, second) = tokio::join!(
        fixture.consent_with_state(REDIRECT, "first", None),
        fixture.consent_with_state(REDIRECT, "second", None),
    );

    let mut forms = Vec::new();
    let mut cookies = std::collections::BTreeMap::new();
    for (response, state) in [(first, "first"), (second, "second")] {
        assert_eq!(response.status(), StatusCode::OK);
        let pair = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let (name, value) = pair.split_once('=').unwrap();
        let name = name.to_owned();
        cookies.insert(name.clone(), value.to_owned());
        let html = response.text().await.unwrap();
        let form_id = html
            .split_once("name=\"form_id\" value=\"")
            .unwrap()
            .1
            .split_once('"')
            .unwrap()
            .0
            .to_owned();
        forms.push((form_id, state, name));
    }

    for (form_id, state, cookie_name) in forms {
        let cookie_header = cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ");
        let response = fixture
            .client
            .post(format!("{}/mcp/oauth/authorize", fixture.base))
            .header(header::COOKIE, cookie_header)
            .header(header::ORIGIN, ORIGIN)
            .form(&[("form_id", form_id.as_str()), ("action", "public")])
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{state}");
        let deletion = response.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(deletion.starts_with(&format!("{cookie_name}=;")));
        assert!(deletion.contains("Max-Age=0"));
        cookies.remove(&cookie_name);
        let html = response.text().await.unwrap();
        let href = html
            .split_once("id=\"callback\" href=\"")
            .unwrap()
            .1
            .split_once('"')
            .unwrap()
            .0;
        let callback = Url::parse(&href.replace("&amp;", "&")).unwrap();
        let params: std::collections::HashMap<_, _> = callback.query_pairs().into_owned().collect();
        assert_eq!(params["state"], state);
        assert!(!params["code"].is_empty());
    }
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

    // Pure Workshop URL lookups remain exempt from Steam ranking regardless of searchTarget,
    // whereas #ID syntax only resolves directly when searchTarget is omitted or "all".
    let public_url = fixture.grant("public").await;
    for (target, sort) in [("title", "trend"), ("description", "toprated")] {
        let url_lookup = fixture
            .tool(
                &public_url,
                "catalog_search",
                json!({
                    "query": "https://steamcommunity.com/sharedfiles/filedetails/?id=5123456",
                    "searchTarget": target,
                    "sort": sort
                }),
            )
            .await;
        assert_eq!(
            url_lookup["result"]["structuredContent"]["items"][0]["workshopId"], "5123456",
            "Workshop URL lookup must succeed locally for searchTarget={target}, sort={sort}"
        );
    }
    let hash_title_trend = fixture
        .tool(
            &public_url,
            "catalog_search",
            json!({"query": "#5123456", "searchTarget": "title", "sort": "trend"}),
        )
        .await;
    assert_eq!(
        hash_title_trend["result"]["structuredContent"]["code"],
        "sort_unavailable"
    );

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

#[tokio::test]
async fn authorization_validation_errors_stay_local_for_dynamic_callbacks() {
    let fixture = Fixture::start_with_proxy(true, true, true).await;
    let dynamic_redirect = "https://dynamic-client.example/callback";
    let registration = fixture
        .client
        .post(format!("{}/mcp/oauth/register", fixture.base))
        .json(&json!({"redirect_uris": [dynamic_redirect]}))
        .send()
        .await
        .unwrap();
    assert_eq!(registration.status(), StatusCode::CREATED);
    let registered: Value = registration.json().await.unwrap();
    let dynamic_id = registered["client_id"].as_str().unwrap();

    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER));
    for (parameter, invalid, code) in [
        ("response_type", "token", "unsupported_response_type"),
        ("scope", "invalid", "invalid_scope"),
        ("resource", "https://wrong.example/mcp", "invalid_request"),
        ("code_challenge_method", "plain", "invalid_request"),
        ("code_challenge", "malformed", "invalid_request"),
    ] {
        for (id, callback, is_dynamic) in [
            (dynamic_id, dynamic_redirect, true),
            ("test", REDIRECT, false),
        ] {
            let response = fixture
                .client
                .get(format!("{}/mcp/oauth/authorize", fixture.base))
                .query(&[
                    ("client_id", id),
                    ("redirect_uri", callback),
                    ("state", "original-state"),
                ])
                .query(
                    &[
                        ("response_type", "code"),
                        ("scope", "catalog:read"),
                        ("resource", RESOURCE),
                        ("code_challenge_method", "S256"),
                        ("code_challenge", &challenge),
                    ]
                    .map(|(key, value)| (key, if key == parameter { invalid } else { value })),
                )
                .send()
                .await
                .unwrap();

            if is_dynamic {
                assert_eq!(response.status(), StatusCode::BAD_REQUEST);
                assert!(!response.headers().contains_key(header::LOCATION));
                let html = response.text().await.unwrap();
                assert!(html.contains(code));
                assert!(!html.contains(dynamic_redirect));
                assert!(!html.contains("original-state"));
            } else {
                assert_eq!(response.status(), StatusCode::SEE_OTHER);
                let location = response.headers()[header::LOCATION].to_str().unwrap();
                let callback = Url::parse(location).unwrap();
                let query: std::collections::HashMap<_, _> = callback.query_pairs().collect();
                assert_eq!(query["error"], code);
                assert_eq!(query["state"], "original-state");
            }
        }
    }
}

#[tokio::test]
async fn dynamic_client_registration_supports_gemini_and_localhost_and_enforces_limits() {
    let fixture = Fixture::start_with_proxy(true, true, true).await;

    let auth_meta: Value = fixture
        .client
        .get(format!(
            "{}/.well-known/oauth-authorization-server",
            fixture.base
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        auth_meta["registration_endpoint"],
        format!("{ORIGIN}/mcp/oauth/register")
    );

    // Invalid DCR requests are rejected with RFC 7591 errors.
    let bad_method = fixture
        .client
        .post(format!("{}/mcp/oauth/register", fixture.base))
        .json(&json!({
            "client_name": "BadClient",
            "redirect_uris": ["https://client.example/cb"],
            "token_endpoint_auth_method": "client_secret_basic"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_method.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        bad_method.json::<Value>().await.unwrap()["error"],
        "invalid_client_metadata"
    );

    for bad_uri in [
        "http://evil.example/cb",
        "http://sub.localhost/cb",
        "https://client.example/cb#frag",
    ] {
        let bad_redirect = fixture
            .client
            .post(format!("{}/mcp/oauth/register", fixture.base))
            .json(&json!({
                "client_name": "BadUri",
                "redirect_uris": [bad_uri]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_redirect.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            bad_redirect.json::<Value>().await.unwrap()["error"],
            "invalid_redirect_uri"
        );
    }

    // Register a Gemini-style per-user HTTPS callback and a localhost loopback callback.
    let gemini_cb = "https://oauth-redirect.googleusercontent.com/r/user_bound_custom-mcp-abc123";
    let reg_resp = fixture
        .client
        .post(format!("{}/mcp/oauth/register", fixture.base))
        .header("x-forwarded-for", "198.51.100.77")
        .json(&json!({
            "client_name": "Gemini",
            "redirect_uris": [gemini_cb, "http://localhost/callback"],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(reg_resp.status(), StatusCode::CREATED);
    assert_eq!(reg_resp.headers()[header::CACHE_CONTROL], "no-store");
    let registered: Value = reg_resp.json().await.unwrap();
    let dcr_client_id = registered["client_id"].as_str().unwrap().to_owned();
    assert!(dcr_client_id.starts_with("dcr_"));
    assert_eq!(registered["client_name"], "Gemini");

    // Complete OAuth consent + token exchange with the dynamically registered Gemini callback.
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER));
    let mut url = Url::parse(&format!("{}/mcp/oauth/authorize", fixture.base)).unwrap();
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &dcr_client_id)
        .append_pair("redirect_uri", gemini_cb)
        .append_pair("resource", RESOURCE)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("scope", "catalog:read")
        .append_pair("state", "dcr-state");
    let consent_resp = fixture.client.get(url).send().await.unwrap();
    assert_eq!(consent_resp.status(), StatusCode::OK);
    let cookie = consent_resp.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let html = consent_resp.text().await.unwrap();
    assert!(html.contains("Gemini"));
    assert!(html.contains("动态注册"));
    let form_id = html
        .split(r#"name="form_id" value=""#)
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_owned();

    let approve_resp = fixture
        .client
        .post(format!("{}/mcp/oauth/authorize", fixture.base))
        .header(header::COOKIE, cookie)
        .header(header::ORIGIN, ORIGIN)
        .form(&[("form_id", form_id.as_str()), ("action", "public")])
        .send()
        .await
        .unwrap();
    assert_eq!(approve_resp.status(), StatusCode::OK);
    let callback_html = approve_resp.text().await.unwrap();
    let href = callback_html
        .split(r#"id="callback" href=""#)
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .replace("&amp;", "&");
    let callback_url = Url::parse(&href).unwrap();
    let code = callback_url
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();

    let token_resp = fixture
        .client
        .post(format!("{}/mcp/oauth/token", fixture.base))
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", dcr_client_id.as_str()),
            ("redirect_uri", gemini_cb),
            ("resource", RESOURCE),
            ("code", code.as_str()),
            ("code_verifier", VERIFIER),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(token_resp.status(), StatusCode::OK);
    let access: Value = token_resp.json().await.unwrap();
    assert!(access["refresh_token"].is_string());
    let result = fixture
        .tool(&access, "catalog_search", json!({"query": "Catalog"}))
        .await;
    assert_eq!(
        result["result"]["structuredContent"]["items"][0]["workshopId"],
        "5123456"
    );

    // Also verify http://localhost:<ephemeral-port>/callback matches registered http://localhost/callback.
    let mut local_url = Url::parse(&format!("{}/mcp/oauth/authorize", fixture.base)).unwrap();
    local_url
        .query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &dcr_client_id)
        .append_pair("redirect_uri", "http://localhost:54321/callback")
        .append_pair("resource", RESOURCE)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    let local_consent = fixture.client.get(local_url).send().await.unwrap();
    assert_eq!(local_consent.status(), StatusCode::OK);

    // DCR is rate-limited per source IP (10 registrations per 300s; 1 already used above).
    for _ in 0..9 {
        let ok = fixture
            .client
            .post(format!("{}/mcp/oauth/register", fixture.base))
            .header("x-forwarded-for", "198.51.100.77")
            .json(&json!({ "redirect_uris": ["https://client.example/cb"] }))
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::CREATED);
    }
    let throttled = fixture
        .client
        .post(format!("{}/mcp/oauth/register", fixture.base))
        .header("x-forwarded-for", "198.51.100.77")
        .json(&json!({ "redirect_uris": ["https://client.example/cb"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(throttled.headers().contains_key(header::RETRY_AFTER));
}

async fn admin_mcp_status(client: &Client, base: &str, admin: &str) -> Value {
    client
        .get(format!("{base}/api/v1/admin/mcp/status"))
        .header("x-admin-token", admin)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

fn token_policy_revision<'a>(status: &'a Value, id: &str) -> &'a str {
    status["tokens"]
        .as_array()
        .unwrap()
        .iter()
        .find(|token| token["id"] == id)
        .unwrap()["policyRevision"]
        .as_str()
        .unwrap()
}

async fn patch_current_mcp(client: &Client, base: &str, admin: &str) -> reqwest::RequestBuilder {
    let status = admin_mcp_status(client, base, admin).await;
    client
        .patch(format!("{base}/api/v1/admin/config/mcp"))
        .header("x-admin-token", admin)
        .header(header::IF_MATCH, status["configRevision"].as_str().unwrap())
}

#[tokio::test]
async fn mcp_overview_only_summarizes_dynamic_clients_and_details_are_paginated() {
    let fixture = Fixture::start(true, true).await;
    let mut registered_ids = Vec::new();
    for callback in [
        "https://one.example/callback",
        "https://two.example/callback",
    ] {
        let registered: Value = fixture
            .client
            .post(format!("{}/mcp/oauth/register", fixture.base))
            .json(&json!({"redirect_uris": [callback]}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        registered_ids.push(registered["client_id"].as_str().unwrap().to_owned());
    }
    registered_ids.sort();

    let overview: Value = fixture
        .client
        .get(format!("{}/api/v1/admin/overview", fixture.base))
        .header("x-admin-token", FIXTURE_ADMIN)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(overview["mcp"]["dynamicClientCount"], 2);
    assert!(overview["mcp"].get("dynamicClients").is_none());
    assert!(!overview
        .to_string()
        .contains("https://one.example/callback"));

    let endpoint = format!("{}/api/v1/admin/mcp/dynamic-clients", fixture.base);
    assert_eq!(
        fixture.client.get(&endpoint).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    for (index, id) in registered_ids.iter().enumerate() {
        let page: Value = fixture
            .client
            .get(&endpoint)
            .header("x-admin-token", FIXTURE_ADMIN)
            .query(&[("page", index + 1), ("pageSize", 1)])
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(page["total"], 2);
        assert_eq!(page["page"], index + 1);
        let clients = page["clients"].as_array().unwrap();
        assert_eq!(clients.len(), 1);
        assert_eq!(clients[0]["clientId"], id.as_str());
        assert_eq!(clients[0]["redirectUris"].as_array().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn stale_mcp_config_saves_cannot_reenable_public_access() {
    let fixture = Fixture::start(true, true).await;
    let token = fixture.grant("public").await;
    let before = admin_mcp_status(&fixture.client, &fixture.base, FIXTURE_ADMIN).await;
    let revision = before["configRevision"].as_str().unwrap();
    let mut disable_public = before["config"].clone();
    disable_public["public"]["enabled"] = json!(false);
    let mut rename = before["config"].clone();
    rename["serverName"] = json!("Draft from the other tab");

    let patch = || {
        fixture
            .client
            .patch(format!("{}/api/v1/admin/config/mcp", fixture.base))
            .header("x-admin-token", FIXTURE_ADMIN)
    };
    let response = patch()
        .header(header::IF_MATCH, revision)
        .json(&disable_public)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        patch().json(&rename).send().await.unwrap().status(),
        StatusCode::PRECONDITION_REQUIRED
    );
    assert_eq!(
        patch()
            .header(header::IF_MATCH, revision)
            .json(&rename)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::PRECONDITION_FAILED
    );
    let after = admin_mcp_status(&fixture.client, &fixture.base, FIXTURE_ADMIN).await;
    assert_ne!(after["configRevision"], before["configRevision"]);
    assert_eq!(after["config"], disable_public);
    assert_eq!(
        fixture
            .rpc(
                token["access_token"].as_str(),
                "tools/list",
                json!({}),
                false
            )
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn admin_mcp_api_hot_reloads_direct_bearer_rotation_and_revocation() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("catalog.toml");
    let mut initial = CatalogConfig::default();
    initial.admin.password = "admin-secret-password".into();
    initial.mcp.enabled = false;
    let store = Arc::new(CatalogConfigStore::new(Some(cfg_path.clone()), initial));
    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let record = serde_json::from_value(json!({
        "workshopId":"5123456","title":"Hot reload fixture","status":"active","source":"steam_kit",
        "fileUrl":"https://invalid.example/file","fetchedAt":"2026-01-01T00:00:00Z"
    }))
    .unwrap();
    repo.upsert_item(&record, false, true).unwrap();
    let server = ServerState::with_components(
        store,
        Arc::clone(&repo),
        Arc::new(MockWorkshopUpstream::new()),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            build_router(server).into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });

    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let admin_token = "admin-secret-password";

    // Initially disabled -> /mcp returns 404.
    let disabled_resp = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .send()
        .await
        .unwrap();
    assert_eq!(disabled_resp.status(), StatusCode::NOT_FOUND);

    assert_eq!(disabled_resp.headers()[header::CACHE_CONTROL], "no-store");
    let discovery_paths = [
        "/.well-known/oauth-protected-resource/mcp",
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-authorization-server",
    ];
    for path in discovery_paths {
        let response = client.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "no-store",
            "{path}"
        );
    }

    // Enable MCP via admin API with custom serverName and DCR enabled (no static clients needed).
    let enable_resp = patch_current_mcp(&client, &base, admin_token)
        .await
        .json(&json!({
            "enabled": true,
            "origin": ORIGIN,
            "serverName": "My L4D2 Catalog",
            "allowDynamicClientRegistration": true,
            "trustedProxyIps": ["127.0.0.1"],
            "imageMaxBytes": 2097152,
            "public": {
                "enabled": true,
                "allowHybrid": false,
                "maxResults": 10,
                "maxPage": 20,
                "quotas": [{"windowSecs": 60, "limit": 10}]
            },
            "clients": []
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(enable_resp.status(), StatusCode::OK);
    let status: Value = enable_resp.json().await.unwrap();
    assert_eq!(status["active"], true);
    assert_eq!(status["endpointUrl"], RESOURCE);

    for path in discovery_paths {
        let response = client.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "no-store",
            "{path}"
        );
    }

    // Without restart, /mcp now returns OAuth 401 challenge.
    let challenge = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .send()
        .await
        .unwrap();
    assert_eq!(challenge.status(), StatusCode::UNAUTHORIZED);

    // Issue a dedicated token with allowDirectBearer = true via admin API.
    let issued_resp = client
        .post(format!("{base}/api/v1/admin/mcp/tokens"))
        .header("x-admin-token", admin_token)
        .json(&json!({
            "id": "self",
            "allowHybrid": false,
            "allowImages": true,
            "allowDirectBearer": true,
            "maxResults": 15,
            "maxPage": 10,
            "quotas": [{"windowSecs": 60, "limit": 5}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(issued_resp.status(), StatusCode::OK);
    assert_eq!(issued_resp.headers()[header::CACHE_CONTROL], "no-store");
    let issued: Value = issued_resp.json().await.unwrap();
    let plaintext = issued["plaintextToken"].as_str().unwrap().to_owned();
    assert!(plaintext.starts_with("l4amcp_"));

    // Direct static Bearer works immediately on /mcp and reports the custom server title.
    let init_resp = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(&plaintext)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "direct-cli", "version": "1.0"}
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(init_resp.status(), StatusCode::OK);
    let init_json: Value = init_resp.json().await.unwrap();
    assert_eq!(
        init_json["result"]["serverInfo"]["title"],
        "My L4D2 Catalog"
    );

    // Turn off allowDirectBearer via PATCH -> direct static Bearer is immediately rejected.
    let original_revision = token_policy_revision(&issued["status"], "self");
    let disable_direct = client
        .patch(format!("{base}/api/v1/admin/mcp/tokens/self"))
        .header("x-admin-token", admin_token)
        .header(header::IF_MATCH, original_revision)
        .json(&json!({
            "allowHybrid": false,
            "allowImages": true,
            "allowDirectBearer": false,
            "maxResults": 15,
            "maxPage": 10,
            "quotas": [{"windowSecs": 60, "limit": 5}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(disable_direct.status(), StatusCode::OK);
    let disabled_status: Value = disable_direct.json().await.unwrap();
    let disabled_revision = token_policy_revision(&disabled_status, "self");
    assert_ne!(original_revision, disabled_revision);
    let stale_policy = json!({
        "allowHybrid": true,
        "allowImages": true,
        "allowDirectBearer": true,
        "maxResults": 15,
        "maxPage": 10,
        "quotas": [{"windowSecs": 60, "limit": 6}]
    });
    let edit_policy = || {
        client
            .patch(format!("{base}/api/v1/admin/mcp/token?id=self"))
            .header("x-admin-token", admin_token)
            .json(&stale_policy)
    };
    assert_eq!(
        edit_policy().send().await.unwrap().status(),
        StatusCode::PRECONDITION_REQUIRED
    );
    assert_eq!(
        edit_policy()
            .header(header::IF_MATCH, original_revision)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::PRECONDITION_FAILED
    );
    let rejected_direct = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(&plaintext)
        .json(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(rejected_direct.status(), StatusCode::UNAUTHORIZED);

    // Re-enable direct bearer, then rotate -> old token immediately rejected, new token works.
    let reenable_direct = client
        .patch(format!("{base}/api/v1/admin/mcp/tokens/self"))
        .header("x-admin-token", admin_token)
        .header(header::IF_MATCH, disabled_revision)
        .json(&json!({
            "allowHybrid": false,
            "allowImages": true,
            "allowDirectBearer": true,
            "maxResults": 15,
            "maxPage": 10,
            "quotas": [{"windowSecs": 60, "limit": 5}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(reenable_direct.status(), StatusCode::OK);
    let reenabled_status: Value = reenable_direct.json().await.unwrap();
    let before_rotate = token_policy_revision(&reenabled_status, "self");
    let rotated: Value = client
        .post(format!("{base}/api/v1/admin/mcp/tokens/self/rotate"))
        .header("x-admin-token", admin_token)
        .header(header::IF_MATCH, before_rotate)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rotated_plaintext = rotated["plaintextToken"].as_str().unwrap().to_owned();
    assert_ne!(rotated_plaintext, plaintext);

    let rotated_revision = token_policy_revision(&rotated["status"], "self");
    assert_ne!(rotated_revision, before_rotate);
    for (method, route) in [
        (reqwest::Method::POST, "token/rotate?id=self"),
        (reqwest::Method::DELETE, "token?id=self"),
    ] {
        let request = || {
            client
                .request(method.clone(), format!("{base}/api/v1/admin/mcp/{route}"))
                .header("x-admin-token", admin_token)
        };
        assert_eq!(
            request().send().await.unwrap().status(),
            StatusCode::PRECONDITION_REQUIRED
        );
        assert_eq!(
            request()
                .header(header::IF_MATCH, before_rotate)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::PRECONDITION_FAILED
        );
    }

    let old_rejected = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(&plaintext)
        .json(&json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(old_rejected.status(), StatusCode::UNAUTHORIZED);

    let new_accepted = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(&rotated_plaintext)
        .json(&json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list", "params": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(new_accepted.status(), StatusCode::OK);

    // Register a dynamic client and verify revoke endpoint clears dynamic clients.
    let dcr = client
        .post(format!("{base}/mcp/oauth/register"))
        .json(&json!({
            "client_name": "RevokeTest",
            "redirect_uris": ["https://client.example/cb"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(dcr.status(), StatusCode::CREATED);
    let before_revoke: Value = client
        .get(format!("{base}/api/v1/admin/mcp/status"))
        .header("x-admin-token", admin_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(before_revoke["dynamicClientCount"], 1);

    let after_revoke: Value = client
        .post(format!("{base}/api/v1/admin/mcp/revoke"))
        .header("x-admin-token", admin_token)
        .json(&json!({"revokeDynamicClients": true}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(after_revoke["dynamicClientCount"], 0);

    // Delete token and verify plaintext secrets were never logged in audit logs.
    let del_resp = client
        .delete(format!("{base}/api/v1/admin/mcp/tokens/self"))
        .header("x-admin-token", admin_token)
        .header(header::IF_MATCH, rotated_revision)
        .send()
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::OK);
    let deleted_rejected = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(&rotated_plaintext)
        .json(&json!({"jsonrpc": "2.0", "id": 5, "method": "tools/list", "params": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(deleted_rejected.status(), StatusCode::UNAUTHORIZED);

    let replacement: Value = client
        .post(format!("{base}/api/v1/admin/mcp/tokens"))
        .header("x-admin-token", admin_token)
        .json(&json!({
            "id": "self",
            "allowHybrid": false,
            "allowImages": true,
            "allowDirectBearer": true,
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let replacement_secret = replacement["plaintextToken"].as_str().unwrap();
    let current_revision = token_policy_revision(&replacement["status"], "self");
    assert_ne!(current_revision, rotated_revision);
    for (method, suffix) in [
        (reqwest::Method::POST, "/rotate"),
        (reqwest::Method::DELETE, ""),
    ] {
        let response = client
            .request(
                method,
                format!("{base}/api/v1/admin/mcp/tokens/self{suffix}"),
            )
            .header("x-admin-token", admin_token)
            .header(header::IF_MATCH, rotated_revision)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PRECONDITION_FAILED);
    }
    let replacement_accepted = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(replacement_secret)
        .json(&json!({"jsonrpc": "2.0", "id": 5, "method": "tools/list", "params": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(replacement_accepted.status(), StatusCode::OK);

    let audits = repo.list_audit_logs(20).unwrap();
    assert!(audits.iter().any(|a| a.action == "mcp_config_update"));
    assert!(audits.iter().any(|a| a.action == "mcp_token_create"));
    assert!(audits.iter().any(|a| a.action == "mcp_token_rotate"));
    assert!(audits.iter().any(|a| a.action == "mcp_sessions_revoke"));
    assert!(audits.iter().any(|a| a.action == "mcp_token_delete"));
    for entry in &audits {
        assert!(!entry.reason.contains(&plaintext));
        assert!(!entry.reason.contains(&rotated_plaintext));
        assert!(!entry.reason.contains(replacement_secret));
    }

    // Persisted catalog.toml reloads cleanly.
    let (reloaded, _) = CatalogConfig::load_or_init(&cfg_path).unwrap();
    assert!(reloaded.mcp.enabled);
    assert_eq!(reloaded.mcp.server_name.as_deref(), Some("My L4D2 Catalog"));
    assert!(reloaded.mcp.allow_dynamic_client_registration);

    task.abort();
}

#[tokio::test]
async fn custom_toolspec_hot_reloads_and_search_exposes_metadata_and_search_target() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("catalog.toml");
    let mut initial = CatalogConfig::default();
    initial.admin.password = "admin-toolspec-secret".into();
    let store = Arc::new(CatalogConfigStore::new(Some(cfg_path), initial));
    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());

    let campaign = serde_json::from_value(json!({
        "workshopId": "7000001",
        "title": "Chernobyl Chapter One",
        "description": "[h1]Custom 5-map campaign[/h1]\n[b]Dark industrial atmosphere[/b] with [CN] guide.",
        "creatorName": "MapMaker",
        "fileType": "item",
        "status": "active",
        "fileSize": 314572800,
        "timeCreated": 1700000000,
        "timeUpdated": 1700001000,
        "subscriptions": 42000,
        "favorites": 3200,
        "tags": ["Campaigns", "Co-op"],
        "dependencies": [{"workshopId": "7000002", "title": "Chernobyl Part 2", "required": true}],
        "source": "steam_kit",
        "fetchedAt": "2026-01-01T00:00:00Z"
    }))
    .unwrap();
    let desc_only_skin = serde_json::from_value(json!({
        "workshopId": "7000003",
        "title": "Anime Flashlight Skin",
        "description": "Inspired by Chernobyl atmosphere, tiny texture replacement.",
        "fileType": "item",
        "status": "active",
        "fileSize": 45000,
        "tags": ["Campaigns", "Textures"],
        "source": "steam_kit",
        "fetchedAt": "2026-01-01T00:00:00Z"
    }))
    .unwrap();
    let curated_collection = serde_json::from_value(json!({
        "workshopId": "7000010",
        "title": "2025 Hidden Gem Campaigns",
        "description": "Hand-picked lesser-known L4D2 campaigns.",
        "fileType": "collection",
        "status": "active",
        "collectionChildren": ["7000001", "7000002"],
        "tags": ["Campaigns"],
        "source": "steam_kit",
        "fetchedAt": "2026-01-01T00:00:00Z"
    }))
    .unwrap();
    repo.upsert_item(&campaign, false, true).unwrap();
    repo.upsert_item(&desc_only_skin, false, true).unwrap();
    repo.upsert_item(&curated_collection, false, true).unwrap();

    let server = ServerState::with_components(
        store,
        Arc::clone(&repo),
        Arc::new(MockWorkshopUpstream::new()),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            build_router(server).into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });

    let client = Client::builder().no_proxy().build().unwrap();
    let admin = "admin-toolspec-secret";

    // Enable MCP with built-in defaults first and issue a direct Bearer token.
    let enable = patch_current_mcp(&client, &base, admin)
        .await
        .json(&json!({
            "enabled": true,
            "origin": ORIGIN,
            "allowDynamicClientRegistration": true,
            "trustedProxyIps": [],
            "imageMaxBytes": 2097152,
            "public": {
                "enabled": true,
                "allowHybrid": false,
                "maxResults": 10,
                "maxPage": 20,
                "quotas": [{"windowSecs": 60, "limit": 20}]
            },
            "clients": []
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(enable.status(), StatusCode::OK);
    let enable_status: Value = enable.json().await.unwrap();
    assert!(enable_status["defaultInstructions"]
        .as_str()
        .unwrap()
        .contains("Back To School"));
    assert!(enable_status["defaultToolDescriptions"]["catalogSearch"]
        .as_str()
        .unwrap()
        .contains("descriptionSnippet"));

    let issued: Value = client
        .post(format!("{base}/api/v1/admin/mcp/tokens"))
        .header("x-admin-token", admin)
        .json(&json!({
            "id": "tester",
            "allowHybrid": false,
            "allowImages": true,
            "allowDirectBearer": true,
            "maxResults": 20,
            "maxPage": 20,
            "quotas": [{"windowSecs": 60, "limit": 50}]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let bearer = issued["plaintextToken"].as_str().unwrap().to_owned();

    // Default initialize includes rich built-in instructions.
    let init_default: Value = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(&bearer)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "spec-test", "version": "1"}
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(init_default["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("NEVER dump page 1"));

    // Hot-reload custom instructions and tool descriptions.
    let custom_resp = patch_current_mcp(&client, &base, admin)
        .await
        .json(&json!({
            "enabled": true,
            "origin": ORIGIN,
            "instructions": "Prefer 2022+ campaigns and skip classics the user already played.",
            "toolDescriptions": {
                "catalogSearch": "Custom search spec for veteran L4D2 player.",
                "catalogGetItem": "Custom item detail spec."
            },
            "allowDynamicClientRegistration": true,
            "trustedProxyIps": [],
            "imageMaxBytes": 2097152,
            "public": {
                "enabled": true,
                "allowHybrid": false,
                "maxResults": 10,
                "maxPage": 20,
                "quotas": [{"windowSecs": 60, "limit": 20}]
            },
            "clients": []
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(custom_resp.status(), StatusCode::OK);

    let init_custom: Value = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(&bearer)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "spec-test", "version": "1"}
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        init_custom["result"]["instructions"],
        "Prefer 2022+ campaigns and skip classics the user already played."
    );

    let list_tools: Value = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(&bearer)
        .json(&json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {}}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tools = list_tools["result"]["tools"].as_array().unwrap();
    let search_tool = tools
        .iter()
        .find(|t| t["name"] == "catalog_search")
        .unwrap();
    let detail_tool = tools
        .iter()
        .find(|t| t["name"] == "catalog_get_item")
        .unwrap();
    assert_eq!(
        search_tool["description"],
        "Custom search spec for veteran L4D2 player."
    );
    assert_eq!(detail_tool["description"], "Custom item detail spec.");
    assert!(search_tool["inputSchema"]["properties"]
        .get("searchTarget")
        .is_some());

    // searchTarget="title" filters out description-only tag spam and returns rich summary fields.
    let title_search: Value = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(&bearer)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "catalog_search",
                "arguments": {"query": "Chernobyl", "searchTarget": "title"}
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let items = title_search["result"]["structuredContent"]["items"]
        .as_array()
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["workshopId"], "7000001");
    assert_eq!(items[0]["fileSize"], 314572800);
    assert_eq!(items[0]["favorites"], 3200);
    assert_eq!(items[0]["timeCreated"], 1700000000);
    assert_eq!(items[0]["dependencyCount"], 1);
    assert_eq!(
        items[0]["descriptionSnippet"],
        "Custom 5-map campaign Dark industrial atmosphere with [CN] guide."
    );

    // catalog_get_item returns dependencies for multi-part campaigns and collectionChildren for collections.
    let item_detail: Value = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(&bearer)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {"name": "catalog_get_item", "arguments": {"workshopId": "7000001"}}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let detail_sc = &item_detail["result"]["structuredContent"];
    assert!(detail_sc.get("descriptionSnippet").is_none());
    assert_eq!(detail_sc["dependencies"][0]["workshopId"], "7000002");
    assert_eq!(detail_sc["dependencies"][0]["title"], "Chernobyl Part 2");

    let col_detail: Value = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(&bearer)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {"name": "catalog_get_item", "arguments": {"workshopId": "7000010"}}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let col_sc = &col_detail["result"]["structuredContent"];
    assert_eq!(col_sc["collectionChildCount"], 2);
    assert_eq!(col_sc["collectionChildren"], json!(["7000001", "7000002"]));

    // #ID with searchTarget="title" is not an exact-ID bypass, so Steam-only sorts still require Steam ranking.
    let trend_title_id: Value = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(&bearer)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "catalog_search",
                "arguments": {"query": "#7000001", "searchTarget": "title", "sort": "trend"}
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        trend_title_id["result"]["structuredContent"]["code"],
        "sort_unavailable"
    );

    // Omitting grant_types defaults to authorization_code only, without a refresh token.
    let no_refresh_reg: Value = client
        .post(format!("{base}/mcp/oauth/register"))
        .json(&json!({
            "client_name": "NoRefresh",
            "redirect_uris": ["https://client.example/no-refresh"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(no_refresh_reg["grant_types"], json!(["authorization_code"]));
    let nr_client_id = no_refresh_reg["client_id"].as_str().unwrap().to_owned();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER));
    let mut nr_auth = Url::parse(&format!("{base}/mcp/oauth/authorize")).unwrap();
    nr_auth
        .query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &nr_client_id)
        .append_pair("redirect_uri", "https://client.example/no-refresh")
        .append_pair("resource", RESOURCE)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    let nr_consent = client.get(nr_auth).send().await.unwrap();
    let nr_cookie = nr_consent.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let nr_html = nr_consent.text().await.unwrap();
    let nr_form_id = nr_html
        .split(r#"name="form_id" value=""#)
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_owned();
    let nr_approve = client
        .post(format!("{base}/mcp/oauth/authorize"))
        .header(header::COOKIE, nr_cookie)
        .header(header::ORIGIN, ORIGIN)
        .form(&[("form_id", nr_form_id.as_str()), ("action", "public")])
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let nr_href = nr_approve
        .split(r#"id="callback" href=""#)
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .replace("&amp;", "&");
    let nr_code = Url::parse(&nr_href)
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();
    let nr_token: Value = client
        .post(format!("{base}/mcp/oauth/token"))
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", nr_client_id.as_str()),
            ("redirect_uri", "https://client.example/no-refresh"),
            ("resource", RESOURCE),
            ("code", nr_code.as_str()),
            ("code_verifier", VERIFIER),
        ])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let nr_access = nr_token["access_token"].as_str().unwrap().to_owned();
    assert!(nr_token.get("refresh_token").is_none());

    // Non-breaking hot-reload keeps active Public OAuth grant alive with updated policy.
    let reload_keep = patch_current_mcp(&client, &base, admin)
        .await
        .json(&json!({
            "enabled": true,
            "origin": ORIGIN,
            "serverName": "Renamed Live",
            "allowDynamicClientRegistration": true,
            "trustedProxyIps": [],
            "imageMaxBytes": 2097152,
            "public": {
                "enabled": true,
                "allowHybrid": false,
                "maxResults": 1,
                "maxPage": 20,
                "quotas": [{"windowSecs": 60, "limit": 20}]
            },
            "clients": []
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(reload_keep.status(), StatusCode::OK);
    let still_valid: Value = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(&nr_access)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {"name": "catalog_search", "arguments": {"pageSize": 5}}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(still_valid["result"]["structuredContent"]["pageSize"], 1);

    // Disabling Public immediately revokes the migrated Public OAuth grant.
    let disable_pub = patch_current_mcp(&client, &base, admin)
        .await
        .json(&json!({
            "enabled": true,
            "origin": ORIGIN,
            "allowDynamicClientRegistration": true,
            "trustedProxyIps": [],
            "imageMaxBytes": 2097152,
            "public": {
                "enabled": false,
                "allowHybrid": false,
                "maxResults": 1,
                "maxPage": 20,
                "quotas": [{"windowSecs": 60, "limit": 20}]
            },
            "clients": []
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(disable_pub.status(), StatusCode::OK);
    let revoked_pub = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(&nr_access)
        .json(&json!({"jsonrpc": "2.0", "id": 9, "method": "tools/list", "params": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(revoked_pub.status(), StatusCode::UNAUTHORIZED);

    task.abort();
}

#[tokio::test]
async fn utf8_malformed_redirect_legacy_token_ids_and_in_progress_oauth_flows_survive_saves() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("catalog.toml");
    let legacy_secret = "legacy-team-east-secret";
    let legacy_hash = hex::encode(Sha256::digest(legacy_secret));
    let dot_hash = hex::encode(Sha256::digest("legacy-dot-secret"));
    let dotdot_hash = hex::encode(Sha256::digest("legacy-dotdot-secret"));
    let rotating_secret = "rotating-token-secret";
    let rotating_hash = hex::encode(Sha256::digest(rotating_secret));

    std::fs::write(
        &cfg_path,
        format!(
            r#"
            [admin]
            password = "admin-review-secret"
            [mcp]
            enabled = true
            origin = "{ORIGIN}"
            allow_dynamic_client_registration = true
            [mcp.public]
            enabled = true
            [mcp.clients.desktop]
            name = "Desktop App"
            redirect_uris = ["http://127.0.0.1/callback", "https://second.client.example/cb"]
            [mcp.tokens."team east"]
            token_sha256 = "{legacy_hash}"
            allow_direct_bearer = true
            [mcp.tokens."."]
            token_sha256 = "{dot_hash}"
            allow_direct_bearer = true
            [mcp.tokens.".."]
            token_sha256 = "{dotdot_hash}"
            [mcp.tokens.rotatable]
            token_sha256 = "{rotating_hash}"
            "#
        ),
    )
    .unwrap();

    // Legacy quoted token ID ("team east") loads cleanly via load_or_init.
    let (loaded, _) = CatalogConfig::load_or_init(&cfg_path).unwrap();
    let store = Arc::new(CatalogConfigStore::new(Some(cfg_path), loaded));
    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    let server = ServerState::with_components(
        store,
        Arc::clone(&repo),
        Arc::new(MockWorkshopUpstream::new()),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            build_router(server).into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });

    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let admin = "admin-review-secret";
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER));

    // 1. UTF-8 multibyte character spanning byte 7 of redirect_uri must return 400 without panicking
    // or poisoning the OAuth runtime mutex.
    let mut bad_utf8_url = Url::parse(&format!("{base}/mcp/oauth/authorize")).unwrap();
    bad_utf8_url
        .query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", "desktop")
        .append_pair("redirect_uri", "http:中文")
        .append_pair("resource", RESOURCE)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    let bad_utf8_resp = client.get(bad_utf8_url).send().await.unwrap();
    assert_eq!(bad_utf8_resp.status(), StatusCode::BAD_REQUEST);

    // Subsequent status and authorization requests still succeed (mutex was not poisoned).
    let status_after_bad: Value = client
        .get(format!("{base}/api/v1/admin/mcp/status"))
        .header("x-admin-token", admin)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status_after_bad["active"], true);

    // 2. Legacy "team east" direct-Bearer token authenticates, can be updated via percent-encoded
    // route, while newly created tokens still reject spaces.
    let legacy_mcp = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(legacy_secret)
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(legacy_mcp.status(), StatusCode::OK);

    let bad_new_token = client
        .post(format!("{base}/api/v1/admin/mcp/tokens"))
        .header("x-admin-token", admin)
        .json(&json!({
            "id": "team west",
            "allowHybrid": false,
            "allowImages": false,
            "allowDirectBearer": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_new_token.status(), StatusCode::BAD_REQUEST);

    let token_status = admin_mcp_status(&client, &base, admin).await;
    let update_legacy = client
        .patch(format!("{base}/api/v1/admin/mcp/tokens/team%20east"))
        .header("x-admin-token", admin)
        .header(
            header::IF_MATCH,
            token_policy_revision(&token_status, "team east"),
        )
        .json(&json!({
            "allowHybrid": false,
            "allowImages": true,
            "allowDirectBearer": true,
            "maxResults": 15,
            "maxPage": 10,
            "quotas": [{"windowSecs": 60, "limit": 30}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(update_legacy.status(), StatusCode::OK);

    // Dot-only legacy token IDs ("." and "..") are manageable via query-addressed routes
    // without WHATWG URL path-segment collapsing.
    let update_dot = client
        .patch(format!("{base}/api/v1/admin/mcp/token?id=."))
        .header("x-admin-token", admin)
        .header(header::IF_MATCH, token_policy_revision(&token_status, "."))
        .json(&json!({
            "allowHybrid": false,
            "allowImages": true,
            "allowDirectBearer": true,
            "maxResults": 12,
            "maxPage": 5,
            "quotas": [{"windowSecs": 60, "limit": 25}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(update_dot.status(), StatusCode::OK);

    let dot_updated_status: Value = update_dot.json().await.unwrap();
    let rotate_dot_resp = client
        .post(format!("{base}/api/v1/admin/mcp/token/rotate?id=."))
        .header("x-admin-token", admin)
        .header(
            header::IF_MATCH,
            token_policy_revision(&dot_updated_status, "."),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(rotate_dot_resp.status(), StatusCode::OK);
    let rotate_dot_json: Value = rotate_dot_resp.json().await.unwrap();
    assert_eq!(rotate_dot_json["tokenId"], ".");
    let new_dot_secret = rotate_dot_json["plaintextToken"].as_str().unwrap();
    let dot_mcp = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .bearer_auth(new_dot_secret)
        .json(&json!({"jsonrpc": "2.0", "id": 101, "method": "tools/list", "params": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(dot_mcp.status(), StatusCode::OK);

    let delete_dotdot = client
        .delete(format!("{base}/api/v1/admin/mcp/token?id=.."))
        .header("x-admin-token", admin)
        .header(
            header::IF_MATCH,
            token_policy_revision(&rotate_dot_json["status"], ".."),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(delete_dotdot.status(), StatusCode::OK);
    let after_dotdot_delete: Value = delete_dotdot.json().await.unwrap();
    assert!(after_dotdot_delete["tokens"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["id"] != ".."));
    assert!(after_dotdot_delete["tokens"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["id"] == "."));

    // Helper to open a consent form and return (form_id, cookie).
    let open_consent = |cb: &'static str| {
        let client = client.clone();
        let base = base.clone();
        let challenge = challenge.clone();
        async move {
            let mut url = Url::parse(&format!("{base}/mcp/oauth/authorize")).unwrap();
            url.query_pairs_mut()
                .append_pair("response_type", "code")
                .append_pair("client_id", "desktop")
                .append_pair("redirect_uri", cb)
                .append_pair("resource", RESOURCE)
                .append_pair("code_challenge", &challenge)
                .append_pair("code_challenge_method", "S256");
            let resp = client.get(url).send().await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            let cookie = resp.headers()[header::SET_COOKIE]
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_owned();
            let html = resp.text().await.unwrap();
            let form_id = html
                .split(r#"name="form_id" value=""#)
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .to_owned();
            (form_id, cookie)
        }
    };

    let extract_code = |html: &str| -> String {
        let href = html
            .split(r#"id="callback" href=""#)
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .replace("&amp;", "&");
        Url::parse(&href)
            .unwrap()
            .query_pairs()
            .find(|(k, _)| k == "code")
            .unwrap()
            .1
            .into_owned()
    };

    // 3. Open in-progress OAuth consent forms and issue unredeemed authorization codes.
    let (open_form_valid, open_cookie_valid) = open_consent(REDIRECT).await;
    let (form_for_code, cookie_for_code) = open_consent(REDIRECT).await;
    let code_html = client
        .post(format!("{base}/mcp/oauth/authorize"))
        .header(header::COOKIE, &cookie_for_code)
        .form(&[("form_id", form_for_code.as_str()), ("action", "public")])
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let unredeemed_valid_code = extract_code(&code_html);

    // Also open a form & unredeemed code on second callback, plus an unredeemed dedicated code on `rotatable`.
    let (open_form_removed_cb, open_cookie_removed_cb) =
        open_consent("https://second.client.example/cb").await;
    let (form_removed_cb_code, cookie_removed_cb_code) =
        open_consent("https://second.client.example/cb").await;
    let removed_cb_code_html = client
        .post(format!("{base}/mcp/oauth/authorize"))
        .header(header::COOKIE, &cookie_removed_cb_code)
        .form(&[
            ("form_id", form_removed_cb_code.as_str()),
            ("action", "public"),
        ])
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let unredeemed_removed_cb_code = extract_code(&removed_cb_code_html);

    let (form_rotatable, cookie_rotatable) = open_consent(REDIRECT).await;
    let rotatable_code_html = client
        .post(format!("{base}/mcp/oauth/authorize"))
        .header(header::COOKIE, &cookie_rotatable)
        .form(&[
            ("form_id", form_rotatable.as_str()),
            ("action", "token"),
            ("token", rotating_secret),
        ])
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let unredeemed_rotatable_code = extract_code(&rotatable_code_html);

    // Unrelated config save (instructions edit) + creating an unrelated token must preserve valid
    // pending consent forms and unredeemed codes!
    let save_instructions = patch_current_mcp(&client, &base, admin)
        .await
        .json(&json!({
            "enabled": true,
            "origin": ORIGIN,
            "instructions": "Updated instructions without breaking open OAuth flows.",
            "allowDynamicClientRegistration": true,
            "trustedProxyIps": [],
            "imageMaxBytes": 2097152,
            "public": {
                "enabled": true,
                "allowHybrid": false,
                "maxResults": 10,
                "maxPage": 20,
                "quotas": [{"windowSecs": 60, "limit": 20}]
            },
            "clients": [{
                "id": "desktop",
                "name": "Desktop App v2",
                "redirectUris": ["http://127.0.0.1/callback", "https://second.client.example/cb"]
            }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(save_instructions.status(), StatusCode::OK);
    let saved_status: Value = save_instructions.json().await.unwrap();
    assert_eq!(saved_status["pendingAuthorizations"], 5);

    let create_unrelated = client
        .post(format!("{base}/api/v1/admin/mcp/tokens"))
        .header("x-admin-token", admin)
        .json(&json!({
            "id": "unrelated-reader",
            "allowHybrid": false,
            "allowImages": false,
            "allowDirectBearer": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_unrelated.status(), StatusCode::OK);

    // Approve the open consent form created before both saves -> succeeds!
    let approve_migrated = client
        .post(format!("{base}/mcp/oauth/authorize"))
        .header(header::COOKIE, &open_cookie_valid)
        .form(&[("form_id", open_form_valid.as_str()), ("action", "public")])
        .send()
        .await
        .unwrap();
    assert_eq!(approve_migrated.status(), StatusCode::OK);
    let code_from_migrated_form = extract_code(&approve_migrated.text().await.unwrap());

    for valid_code in [&unredeemed_valid_code, &code_from_migrated_form] {
        let exch = client
            .post(format!("{base}/mcp/oauth/token"))
            .form(&[
                ("grant_type", "authorization_code"),
                ("client_id", "desktop"),
                ("redirect_uri", REDIRECT),
                ("resource", RESOURCE),
                ("code", valid_code.as_str()),
                ("code_verifier", VERIFIER),
            ])
            .send()
            .await
            .unwrap();
        assert_eq!(exch.status(), StatusCode::OK);
    }

    let issue_grant = |redirect| {
        let client = &client;
        let base = &base;
        async move {
            let (form, cookie) = open_consent(redirect).await;
            let approved = client
                .post(format!("{base}/mcp/oauth/authorize"))
                .header(header::COOKIE, cookie)
                .form(&[("form_id", form.as_str()), ("action", "public")])
                .send()
                .await
                .unwrap();
            let code = extract_code(&approved.error_for_status().unwrap().text().await.unwrap());
            client
                .post(format!("{base}/mcp/oauth/token"))
                .form(&[
                    ("grant_type", "authorization_code"),
                    ("client_id", "desktop"),
                    ("redirect_uri", redirect),
                    ("resource", RESOURCE),
                    ("code", code.as_str()),
                    ("code_verifier", VERIFIER),
                ])
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    let removed_grant = issue_grant("https://second.client.example/cb").await;
    let kept_grant = issue_grant(REDIRECT).await;

    // Now remove https://second.client.example/cb from desktop's callbacks and rotate `rotatable`.
    // In-progress records tied to the removed callback or rotated token must NOT remain redeemable.
    let drop_second_cb = patch_current_mcp(&client, &base, admin)
        .await
        .json(&json!({
            "enabled": true,
            "origin": ORIGIN,
            "allowDynamicClientRegistration": true,
            "trustedProxyIps": [],
            "imageMaxBytes": 2097152,
            "public": {
                "enabled": true,
                "allowHybrid": false,
                "maxResults": 10,
                "maxPage": 20,
                "quotas": [{"windowSecs": 60, "limit": 20}]
            },
            "clients": [{
                "id": "desktop",
                "name": "Desktop App v2",
                "redirectUris": ["http://127.0.0.1/callback"]
            }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(drop_second_cb.status(), StatusCode::OK);

    for (grant, expected_access, expected_refresh) in [
        (
            &removed_grant,
            StatusCode::UNAUTHORIZED,
            StatusCode::BAD_REQUEST,
        ),
        (&kept_grant, StatusCode::OK, StatusCode::OK),
    ] {
        let listed = client
            .post(format!("{base}/mcp"))
            .header(header::HOST, "catalog.example.test:8443")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .bearer_auth(grant["access_token"].as_str().unwrap())
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
            .send()
            .await
            .unwrap();
        assert_eq!(listed.status(), expected_access);

        let refreshed = client
            .post(format!("{base}/mcp/oauth/token"))
            .form(&[
                ("grant_type", "refresh_token"),
                ("client_id", "desktop"),
                ("resource", RESOURCE),
                ("refresh_token", grant["refresh_token"].as_str().unwrap()),
            ])
            .send()
            .await
            .unwrap();
        assert_eq!(refreshed.status(), expected_refresh);
        if expected_refresh == StatusCode::BAD_REQUEST {
            assert_eq!(
                refreshed.json::<Value>().await.unwrap()["error"],
                "invalid_grant"
            );
        }
    }

    let callback_status: Value = drop_second_cb.json().await.unwrap();
    let rotate_resp = client
        .post(format!("{base}/api/v1/admin/mcp/tokens/rotatable/rotate"))
        .header("x-admin-token", admin)
        .header(
            header::IF_MATCH,
            token_policy_revision(&callback_status, "rotatable"),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(rotate_resp.status(), StatusCode::OK);

    let stale_form_resp = client
        .post(format!("{base}/mcp/oauth/authorize"))
        .header(header::COOKIE, &open_cookie_removed_cb)
        .form(&[
            ("form_id", open_form_removed_cb.as_str()),
            ("action", "public"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(stale_form_resp.status(), StatusCode::BAD_REQUEST);

    let stale_cb_code_resp = client
        .post(format!("{base}/mcp/oauth/token"))
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", "desktop"),
            ("redirect_uri", "https://second.client.example/cb"),
            ("resource", RESOURCE),
            ("code", unredeemed_removed_cb_code.as_str()),
            ("code_verifier", VERIFIER),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(stale_cb_code_resp.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        stale_cb_code_resp.json::<Value>().await.unwrap()["error"],
        "invalid_grant"
    );

    let rotated_code_resp = client
        .post(format!("{base}/mcp/oauth/token"))
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", "desktop"),
            ("redirect_uri", REDIRECT),
            ("resource", RESOURCE),
            ("code", unredeemed_rotatable_code.as_str()),
            ("code_verifier", VERIFIER),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(rotated_code_resp.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        rotated_code_resp.json::<Value>().await.unwrap()["error"],
        "invalid_grant"
    );

    task.abort();
}

#[tokio::test]
async fn detail_returns_default_image_urls_and_get_image_fetches_steam_previews() {
    use axum::routing::get;
    use base64::engine::general_purpose::STANDARD as BASE64_STD;

    // Tiny valid 1x1 PNG (67 bytes) and 1x1 GIF for distinct cover vs gallery payloads.
    let cover_png: Vec<u8> = {
        let mut buf = Vec::new();
        let img = image::RgbaImage::from_pixel(1, 1, image::Rgba([20, 140, 220, 255]));
        img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        buf
    };
    let gallery_png: Vec<u8> = {
        let mut buf = Vec::new();
        let img = image::RgbaImage::from_pixel(2, 1, image::Rgba([240, 80, 40, 255]));
        img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        buf
    };
    let cover_resp = cover_png.clone();
    let gallery_resp = gallery_png.clone();

    let img_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let img_base = format!(
        "http://127.0.0.1:{}",
        img_listener.local_addr().unwrap().port()
    );
    let img_app = axum::Router::new()
        .route(
            "/ugc/cover.png",
            get(move || {
                let body = cover_resp.clone();
                async move { ([(header::CONTENT_TYPE, "image/png")], body) }
            }),
        )
        .route(
            "/ugc/gallery-1.png",
            get(move || {
                let body = gallery_resp.clone();
                async move { ([(header::CONTENT_TYPE, "image/png")], body) }
            }),
        );
    let img_task = tokio::spawn(async move {
        axum::serve(img_listener, img_app).await.unwrap();
    });

    let token_hash = hex::encode(Sha256::digest(SECRET));
    let config: CatalogConfig = toml::from_str(&format!(
        r#"
        [admin]
        password = "{FIXTURE_ADMIN}"
        [mcp]
        enabled = true
        origin = "{ORIGIN}"
        [mcp.public]
        enabled = true
        quotas = [{{window_secs = 60, limit = 10}}]
        [mcp.clients.test]
        redirect_uris = ["http://127.0.0.1/callback"]
        [mcp.tokens.test]
        token_sha256 = "{token_hash}"
        allow_images = true
        allow_hybrid = true
        allow_direct_bearer = true
        quotas = [{{window_secs = 60, limit = 20}}]
    "#
    ))
    .unwrap();

    let upstream = Arc::new(MockWorkshopUpstream::new());
    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());

    // 1. Locally indexed item with Steam CDN preview + gallery URLs (plus a duplicate and untrusted URL).
    let indexed_item = serde_json::from_value(json!({
        "workshopId": "8100001",
        "title": "Indexed campaign",
        "status": "active",
        "source": "steam_kit",
        "previewUrl": "http://images.steamusercontent.com/ugc/8100001/COVER/",
        "previews": [
            {"url": "https://images.steamusercontent.com/ugc/8100001/COVER/", "previewType": 0},
            {"url": "http://images.steamusercontent.com/ugc/8100001/SHOT1/", "previewType": 0},
            {"url": "https://invalid.example/untrusted.png", "previewType": 0},
            {"url": "https://images.steamusercontent.com/ugc/8100001/YT/", "previewType": 1}
        ],
        "fetchedAt": "2026-01-01T00:00:00Z"
    }))
    .unwrap();
    repo.upsert_item(&indexed_item, false, true).unwrap();

    // 2. Unindexed item with untrusted previewUrl only -> previewUrl must be null, galleryUrls [].
    let untrusted_item = serde_json::from_value(json!({
        "workshopId": "8100002",
        "title": "Untrusted preview item",
        "status": "active",
        "source": "steam_kit",
        "previewUrl": "https://invalid.example/private",
        "fetchedAt": "2026-01-01T00:00:00Z"
    }))
    .unwrap();
    repo.upsert_item(&untrusted_item, false, true).unwrap();

    // 3. Unindexed Steam-only item (only in MockWorkshopUpstream, served by local mock image server).
    let cover_url = format!("{img_base}/ugc/cover.png");
    let gallery_url = format!("{img_base}/ugc/gallery-1.png");
    let steam_only_item = serde_json::from_value(json!({
        "workshopId": "8100003",
        "title": "Steam live item",
        "status": "active",
        "source": "steam_kit",
        "previewUrl": cover_url,
        "previews": [
            {"url": cover_url, "previewType": 0},
            {"url": gallery_url, "previewType": 0}
        ],
        "fetchedAt": "2026-01-01T00:00:00Z"
    }))
    .unwrap();
    upstream.insert_outcome(
        WorkshopId(8100003),
        WorkshopFetchOutcome::Found {
            item: steam_only_item,
        },
    );

    let state = ServerState::with_components(
        Arc::new(CatalogConfigStore::new(None, config)),
        Arc::clone(&repo),
        upstream.clone(),
    );
    state.filter.set_allow_loopback_image_urls_for_testing(true);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server_task = tokio::spawn(async move {
        axum::serve(
            listener,
            build_router(state).into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });

    let fixture = Fixture {
        client: Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap(),
        base,
        task: server_task,
        peers: Arc::new(Mutex::new(Vec::new())),
        upstream,
        repo,
    };

    // Public grant (allow_images = false) still receives previewUrl + galleryUrls by default in catalog_get_item.
    let public = fixture.grant("public").await;
    let pub_detail = fixture
        .tool(
            &public,
            "catalog_get_item",
            json!({"workshopId": "8100001"}),
        )
        .await;
    let pub_sc = &pub_detail["result"]["structuredContent"];
    assert_eq!(
        pub_sc["previewUrl"],
        "https://images.steamusercontent.com/ugc/8100001/COVER/"
    );
    assert_eq!(
        pub_sc["galleryUrls"],
        json!(["https://images.steamusercontent.com/ugc/8100001/SHOT1/"])
    );
    assert!(pub_sc.get("previewCount").is_none());

    let pub_untrusted = fixture
        .tool(
            &public,
            "catalog_get_item",
            json!({"workshopId": "8100002"}),
        )
        .await;
    assert!(pub_untrusted["result"]["structuredContent"]["previewUrl"].is_null());
    assert_eq!(
        pub_untrusted["result"]["structuredContent"]["galleryUrls"],
        json!([])
    );

    // Dedicated grant (allow_images = true, allow_hybrid = true) fetches unindexed item from Steam,
    // gets previewUrl + galleryUrls + previewCount = 2, and fetches actual images via catalog_get_image.
    let dedicated = json!({"access_token": SECRET});
    let hybrid_detail = fixture
        .tool(
            &dedicated,
            "catalog_get_item",
            json!({"workshopId": "8100003"}),
        )
        .await;
    let hybrid_sc = &hybrid_detail["result"]["structuredContent"];
    assert_eq!(hybrid_sc["previewUrl"], cover_url);
    assert_eq!(hybrid_sc["galleryUrls"], json!([gallery_url]));
    assert_eq!(hybrid_sc["previewCount"], 2);

    // Fetch cover via workshopId + imageIndex = 0 on unindexed hybrid item -> returns MCP image ContentBlock.
    let img_by_id = fixture
        .tool(
            &dedicated,
            "catalog_get_image",
            json!({"workshopId": "8100003", "imageIndex": 0}),
        )
        .await;
    let block0 = &img_by_id["result"]["content"][0];
    assert_eq!(block0["type"], "image");
    assert_eq!(block0["mimeType"], "image/png");
    assert_eq!(block0["data"], BASE64_STD.encode(&cover_png));

    // Fetch gallery image directly via Steam image URL returned by catalog_get_item -> returns MCP image ContentBlock.
    let img_by_url = fixture
        .tool(&dedicated, "catalog_get_image", json!({"url": gallery_url}))
        .await;
    let block1 = &img_by_url["result"]["content"][0];
    assert_eq!(block1["type"], "image");
    assert_eq!(block1["mimeType"], "image/png");
    assert_eq!(block1["data"], BASE64_STD.encode(&gallery_png));

    // Untrusted URL in catalog_get_image is rejected with invalid_arguments.
    let rejected_url = fixture
        .tool(
            &dedicated,
            "catalog_get_image",
            json!({"url": "https://invalid.example/ssrf.png"}),
        )
        .await;
    assert_eq!(
        rejected_url["result"]["structuredContent"]["code"],
        "invalid_arguments"
    );

    img_task.abort();
}
