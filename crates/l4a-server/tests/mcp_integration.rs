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
const FIXTURE_ADMIN: &str = "fixture-admin-password";

struct Fixture {
    client: Client,
    base: String,
    task: JoinHandle<()>,
    peers: Arc<Mutex<Vec<SocketAddr>>>,
    upstream: Arc<MockWorkshopUpstream>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Fixture {
    async fn start(enabled: bool, default_source: &str, allow_images: bool) -> Self {
        let config: CatalogConfig = toml::from_str(&format!(
            r#"
            [admin]
            password = "{FIXTURE_ADMIN}"
            [search]
            default_source = "{default_source}"
            [mcp]
            enabled = {enabled}
            origin = "{ORIGIN}"
            allow_images = {allow_images}
            max_results = 1
            max_page = 20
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
            repo,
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
        }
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

    async fn tool(&self, token: Option<&str>, name: &str, args: Value) -> Value {
        let response = self
            .rpc(
                token,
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

async fn patch_current_mcp(client: &Client, base: &str, admin: &str) -> reqwest::RequestBuilder {
    let status = admin_mcp_status(client, base, admin).await;
    client
        .patch(format!("{base}/api/v1/admin/config/mcp"))
        .header("x-admin-token", admin)
        .header(header::IF_MATCH, status["configRevision"].as_str().unwrap())
}

#[tokio::test]
async fn mcp_works_without_auth_and_supports_all_protocol_versions() {
    let disabled = Fixture::start(false, "catalog", false).await;
    assert_eq!(
        disabled
            .rpc(None, "tools/list", json!({}), false)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );

    let fixture = Fixture::start(true, "catalog", false).await;
    for version in ["2025-06-18", "2025-11-25"] {
        let initialized = fixture
            .rpc(
                None,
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
        assert!(!initialized.headers().contains_key("Mcp-Session-Id"));
        assert_eq!(
            initialized.json::<Value>().await.unwrap()["result"]["protocolVersion"],
            version
        );
    }

    let discovery = fixture.rpc(None, "server/discover", json!({}), true).await;
    assert_eq!(discovery.status(), StatusCode::OK);
    assert!(
        discovery.json::<Value>().await.unwrap()["result"]["capabilities"]["tools"].is_object()
    );

    for (token, modern) in [(None, false), (Some("arbitrary-token"), true)] {
        let response = fixture.rpc(token, "tools/list", json!({}), modern).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            response.json::<Value>().await.unwrap()["result"]["tools"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }

    let with_cookie = fixture
        .client
        .post(format!("{}/mcp", fixture.base))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header(header::COOKIE, "l4a_admin_session=forged")
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .send()
        .await
        .unwrap();
    assert_eq!(with_cookie.status(), StatusCode::OK);

    let peers = fixture.peers.lock().unwrap();
    assert_eq!(
        peers[peers.len() - 2..]
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        1
    );
}

#[tokio::test]
async fn oauth_endpoints_short_circuit_without_consent_page_or_client_registration() {
    let fixture = Fixture::start(true, "catalog", false).await;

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
    assert_eq!(
        auth_meta["authorization_endpoint"],
        format!("{ORIGIN}/mcp/oauth/authorize")
    );
    assert_eq!(
        auth_meta["token_endpoint"],
        format!("{ORIGIN}/mcp/oauth/token")
    );

    // 1. Dynamic client registration succeeds statelessly for Gemini/localhost callbacks.
    let gemini_cb = "https://oauth-redirect.googleusercontent.com/r/user_bound_custom-mcp-abc123";
    let reg_resp = fixture
        .client
        .post(format!("{}/mcp/oauth/register", fixture.base))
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

    // 2. /mcp/oauth/authorize short-circuits directly to callback for both DCR and unregistered clients.
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER));
    let redirect_with_query = format!("{REDIRECT}?existing=1");
    for (client_id, redirect_uri, state) in [
        (dcr_client_id.as_str(), gemini_cb, "dcr-state"),
        (
            "unregistered-cursor-client",
            redirect_with_query.as_str(),
            "direct & <state>",
        ),
    ] {
        let auth_resp = fixture
            .client
            .get(format!("{}/mcp/oauth/authorize", fixture.base))
            .query(&[
                ("response_type", "code"),
                ("client_id", client_id),
                ("redirect_uri", redirect_uri),
                ("resource", RESOURCE),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
                ("state", state),
            ])
            .send()
            .await
            .unwrap();
        assert_eq!(auth_resp.status(), StatusCode::SEE_OTHER);
        assert_eq!(auth_resp.headers()[header::REFERRER_POLICY], "no-referrer");
        assert!(!auth_resp.headers().contains_key(header::SET_COOKIE));
        let location = auth_resp.headers()[header::LOCATION].to_str().unwrap();
        let callback = Url::parse(location).unwrap();
        let params: std::collections::HashMap<_, _> = callback.query_pairs().into_owned().collect();
        assert!(!params["code"].is_empty());
        assert_eq!(params["iss"], ORIGIN);
        assert_eq!(params["state"], state);
        if redirect_uri == redirect_with_query {
            assert_eq!(params["existing"], "1");
        }
    }

    // POST /mcp/oauth/authorize is gone (no consent form).
    let post_authorize = fixture
        .client
        .post(format!("{}/mcp/oauth/authorize", fixture.base))
        .form(&[("action", "public")])
        .send()
        .await
        .unwrap();
    assert_eq!(post_authorize.status(), StatusCode::METHOD_NOT_ALLOWED);

    // Unsafe redirect URIs are still rejected locally.
    for bad_uri in ["http://evil.example/cb", "javascript:alert(1)"] {
        let rejected = fixture
            .client
            .get(format!("{}/mcp/oauth/authorize", fixture.base))
            .query(&[("response_type", "code"), ("redirect_uri", bad_uri)])
            .send()
            .await
            .unwrap();
        assert_eq!(rejected.status(), StatusCode::BAD_REQUEST, "{bad_uri}");
        assert!(!rejected.headers().contains_key(header::LOCATION));
    }

    // 3. /mcp/oauth/token issues access + refresh tokens for both authorization_code and refresh_token.
    let token_resp = fixture
        .client
        .post(format!("{}/mcp/oauth/token", fixture.base))
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", "unregistered-cursor-client"),
            ("redirect_uri", REDIRECT),
            ("code", "any-code"),
            ("code_verifier", VERIFIER),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(token_resp.status(), StatusCode::OK);
    assert_eq!(token_resp.headers()[header::CACHE_CONTROL], "no-store");
    let token_json: Value = token_resp.json().await.unwrap();
    let access_token = token_json["access_token"].as_str().unwrap();
    let refresh_token = token_json["refresh_token"].as_str().unwrap();

    let refresh_resp = fixture
        .client
        .post(format!("{}/mcp/oauth/token", fixture.base))
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(refresh_resp.status(), StatusCode::OK);
    let refreshed_json: Value = refresh_resp.json().await.unwrap();
    let refreshed_access = refreshed_json["access_token"].as_str().unwrap();

    // 4. Both OAuth-issued tokens and unauthenticated requests call MCP tools cleanly.
    for bearer in [None, Some(access_token), Some(refreshed_access)] {
        let res = fixture
            .tool(bearer, "catalog_search", json!({"query": "#5123456"}))
            .await;
        assert_eq!(
            res["result"]["structuredContent"]["items"][0]["workshopId"],
            "5123456"
        );
    }
}

#[tokio::test]
async fn mcp_rejects_disallowed_hosts_and_origins() {
    let fixture = Fixture::start(true, "catalog", false).await;
    for host in ["localhost", "127.0.0.1:8787", "[::1]:8787", "evil.example"] {
        let response = fixture
            .client
            .post(format!("{}/mcp", fixture.base))
            .header(header::HOST, host)
            .header(header::ACCEPT, "application/json, text/event-stream")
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

    let foreign_origin = fixture
        .client
        .post(format!("{}/mcp", fixture.base))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ORIGIN, "https://evil.example")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .send()
        .await
        .unwrap();
    assert_eq!(foreign_origin.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn catalog_default_keeps_search_local_and_steam_sorts_unavailable() {
    let fixture = Fixture::start(true, "catalog", false).await;
    let denied = fixture
        .tool(None, "catalog_get_image", json!({"workshopId":"5123456"}))
        .await;
    assert_eq!(denied["error"]["code"], -32602);

    let result = fixture
        .tool(
            None,
            "catalog_search",
            json!({"query":"#5123456","pageSize":100}),
        )
        .await;
    assert_eq!(result["result"]["structuredContent"]["pageSize"], 1);
    assert_eq!(result["result"]["structuredContent"]["source"], "catalog");
    assert_eq!(result["result"]["structuredContent"]["mode"], "catalog");
    assert_eq!(
        result["result"]["structuredContent"]["items"][0]["workshopId"],
        "5123456"
    );
    assert!(result["result"]["structuredContent"]["items"][0]
        .get("fileUrl")
        .is_none());

    for sort in ["trend", "toprated"] {
        let err = fixture
            .tool(None, "catalog_search", json!({"sort":sort}))
            .await;
        assert_eq!(
            err["result"]["structuredContent"]["code"],
            "sort_unavailable"
        );
    }

    // Exact #ID (with searchTarget omitted or "all") and Workshop URL bypass Steam ranking requirement.
    let exact_trend = fixture
        .tool(
            None,
            "catalog_search",
            json!({"query":"#5123456","sort":"trend"}),
        )
        .await;
    assert_eq!(
        exact_trend["result"]["structuredContent"]["items"][0]["workshopId"],
        "5123456"
    );
    for (target, sort) in [("title", "trend"), ("description", "toprated")] {
        let url_lookup = fixture
            .tool(
                None,
                "catalog_search",
                json!({
                    "query": "https://steamcommunity.com/sharedfiles/filedetails/?id=5123456",
                    "searchTarget": target,
                    "sort": sort
                }),
            )
            .await;
        assert_eq!(
            url_lookup["result"]["structuredContent"]["items"][0]["workshopId"],
            "5123456"
        );
    }
    let hash_title_trend = fixture
        .tool(
            None,
            "catalog_search",
            json!({"query": "#5123456", "searchTarget": "title", "sort": "trend"}),
        )
        .await;
    assert_eq!(
        hash_title_trend["result"]["structuredContent"]["code"],
        "sort_unavailable"
    );

    assert!(fixture.upstream.recorded_searches().is_empty());
    assert_eq!(fixture.upstream.fetch_count(WorkshopId(999999)), 0);
}

#[tokio::test]
async fn steam_ranking_sorts_do_not_return_local_subscription_order() {
    let fixture = Fixture::start(true, "steam", false).await;
    fixture.upstream.set_fail_searches(true);
    let fallback = fixture
        .tool(None, "catalog_search", json!({"sort":"trend"}))
        .await;
    assert_eq!(
        fallback["result"]["structuredContent"]["code"],
        "sort_unavailable"
    );
    assert!(!fixture.upstream.recorded_searches().is_empty());

    let fixture = Fixture::start(true, "steam", false).await;
    let empty = fixture
        .tool(
            None,
            "catalog_search",
            json!({"sort":"trend","query":"no Workshop match for this test query"}),
        )
        .await;
    assert_eq!(empty["result"]["structuredContent"]["total"], 0);
    assert_eq!(empty["result"]["structuredContent"]["source"], "steam");
    assert_eq!(empty["result"]["structuredContent"]["mode"], "steam");
}

#[tokio::test]
async fn empty_steam_rankings_exclude_local_matches() {
    for (sort, query_type) in [
        ("trend", QUERY_TYPE_RANKED_BY_TREND),
        ("toprated", QUERY_TYPE_RANKED_BY_VOTE),
    ] {
        let fixture = Fixture::start(true, "steam", false).await;
        let ranked = fixture
            .tool(
                None,
                "catalog_search",
                json!({"query":"Catalog fixture","sort":sort}),
            )
            .await;
        let result = &ranked["result"]["structuredContent"];
        assert_eq!(result["items"], json!([]), "{sort}: {ranked}");
        assert_eq!(result["total"], 0, "{sort}: {ranked}");
        assert_eq!(result["hasMore"], false, "{sort}: {ranked}");
        assert_eq!(result["source"], "steam", "{sort}: {ranked}");
        assert_eq!(result["mode"], "steam", "{sort}: {ranked}");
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
        let fixture = Fixture::start(true, "steam", false).await;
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
        fixture.upstream.insert_search_page(
            SteamSearchRequest {
                query_type,
                file_type: MATCHING_FILE_TYPE_ITEMS,
                page: 2,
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
                outcomes: vec![],
            },
        );

        let page1 = fixture
            .tool(
                None,
                "catalog_search",
                json!({"query":"fixture","sort":sort,"page":1,"pageSize":1}),
            )
            .await;
        assert_eq!(
            page1["result"]["structuredContent"]["items"][0]["workshopId"],
            "5123457"
        );
        assert_eq!(page1["result"]["structuredContent"]["source"], "steam");
        assert_eq!(page1["result"]["structuredContent"]["mode"], "steam");

        let ranked = fixture
            .tool(
                None,
                "catalog_search",
                json!({"query":"fixture","sort":sort,"page":2,"pageSize":1}),
            )
            .await;
        let result = &ranked["result"]["structuredContent"];
        assert_eq!(result["items"], json!([]), "{sort}: {ranked}");
        assert_eq!(result["total"], 1, "{sort}: {ranked}");
        assert_eq!(result["hasMore"], false, "{sort}: {ranked}");
        assert_eq!(result["source"], "steam", "{sort}: {ranked}");
        assert_eq!(result["mode"], "steam", "{sort}: {ranked}");

        // HTTP search no longer merges local-only items into Steam pages either.
        let http_resp = fixture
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
            .unwrap();
        assert_eq!(http_resp.headers()["x-l4a-search-source"], "steam");
        assert_eq!(http_resp.headers()["x-l4a-search-mode"], "steam");
        let http: Value = http_resp.json().await.unwrap();
        assert_eq!(http["total"], 1, "{sort}: {http}");
        assert_eq!(http["items"], json!([]), "{sort}: {http}");
    }
}

#[tokio::test]
async fn admin_mcp_api_hot_reloads_config_toolspec_and_image_exposure() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("catalog.toml");
    let mut initial = CatalogConfig::default();
    initial.admin.password = "admin-secret-password".into();
    initial.search.default_source = l4a_protocol::SearchSource::Catalog;
    initial.mcp.enabled = false;
    let store = Arc::new(CatalogConfigStore::new(Some(cfg_path.clone()), initial));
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

    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let admin = "admin-secret-password";

    // Initially disabled -> /mcp & OAuth discovery return 404.
    for path in [
        "/mcp",
        "/.well-known/oauth-protected-resource/mcp",
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-authorization-server",
    ] {
        let response = client
            .get(format!("{base}{path}"))
            .header(header::HOST, "catalog.example.test:8443")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "no-store",
            "{path}"
        );
    }

    // Removed token / dynamic-client / revoke admin endpoints are gone.
    assert_eq!(
        client
            .get(format!("{base}/api/v1/admin/mcp/dynamic-clients"))
            .header("x-admin-token", admin)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client
            .post(format!("{base}/api/v1/admin/mcp/tokens"))
            .header("x-admin-token", admin)
            .json(&json!({"id": "x"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );

    // Concurrency guard: missing or stale If-Match returns 428 / 412.
    let before = admin_mcp_status(&client, &base, admin).await;
    let stale_revision = before["configRevision"].as_str().unwrap();
    assert!(before["defaultInstructions"]
        .as_str()
        .unwrap()
        .contains("Back To School"));
    assert!(before["defaultToolDescriptions"]["catalogSearch"]
        .as_str()
        .unwrap()
        .contains("descriptionSnippet"));

    assert_eq!(
        client
            .patch(format!("{base}/api/v1/admin/config/mcp"))
            .header("x-admin-token", admin)
            .json(&json!({
                "enabled": true,
                "origin": ORIGIN,
                "allowImages": false,
                "maxResults": 20,
                "maxPage": 20,
                "imageMaxBytes": 2097152
            }))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::PRECONDITION_REQUIRED
    );

    let enable_resp = patch_current_mcp(&client, &base, admin)
        .await
        .json(&json!({
            "enabled": true,
            "origin": ORIGIN,
            "serverName": "My L4D2 Catalog",
            "allowImages": false,
            "maxResults": 15,
            "maxPage": 10,
            "imageMaxBytes": 2097152
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(enable_resp.status(), StatusCode::OK);
    let status: Value = enable_resp.json().await.unwrap();
    assert_eq!(status["active"], true);
    assert_eq!(status["endpointUrl"], RESOURCE);

    // Stale revision fails with 412.
    assert_eq!(
        client
            .patch(format!("{base}/api/v1/admin/config/mcp"))
            .header("x-admin-token", admin)
            .header(header::IF_MATCH, stale_revision)
            .json(&json!({
                "enabled": false,
                "allowImages": false,
                "maxResults": 20,
                "maxPage": 20,
                "imageMaxBytes": 2097152
            }))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::PRECONDITION_FAILED
    );

    // Default initialize reflects serverName & built-in instructions, without auth.
    let init_default: Value = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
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
    assert_eq!(
        init_default["result"]["serverInfo"]["title"],
        "My L4D2 Catalog"
    );
    assert!(init_default["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("NEVER dump page 1"));

    // allow_images = false exposes only 2 tools.
    let two_tools: Value = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .json(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(two_tools["result"]["tools"].as_array().unwrap().len(), 2);

    // Hot-reload custom instructions, custom tool descriptions, and enable allowImages.
    let custom_resp = patch_current_mcp(&client, &base, admin)
        .await
        .json(&json!({
            "enabled": true,
            "origin": ORIGIN,
            "serverName": "Custom L4D2 Catalog",
            "instructions": "Prefer 2022+ campaigns and skip classics the user already played.",
            "toolDescriptions": {
                "catalogSearch": "Custom search spec for veteran L4D2 player.",
                "catalogGetItem": "Custom item detail spec.",
                "catalogGetImage": "Custom image spec."
            },
            "allowImages": true,
            "maxResults": 10,
            "maxPage": 20,
            "imageMaxBytes": 2097152
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(custom_resp.status(), StatusCode::OK);

    let init_custom: Value = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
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
        .json(&json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list", "params": {}}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tools = list_tools["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 3);
    for tool_name in ["catalog_search", "catalog_get_item", "catalog_get_image"] {
        let tool = tools.iter().find(|t| t["name"] == tool_name).unwrap();
        assert_eq!(
            tool["inputSchema"]["properties"]["source"]["enum"],
            json!(["steam", "catalog"]),
            "{tool_name} schema should expose source override"
        );
    }
    assert_eq!(
        tools
            .iter()
            .find(|t| t["name"] == "catalog_search")
            .unwrap()["description"],
        "Custom search spec for veteran L4D2 player."
    );
    assert_eq!(
        tools
            .iter()
            .find(|t| t["name"] == "catalog_get_item")
            .unwrap()["description"],
        "Custom item detail spec."
    );
    assert_eq!(
        tools
            .iter()
            .find(|t| t["name"] == "catalog_get_image")
            .unwrap()["description"],
        "Custom image spec."
    );

    // searchTarget="title" filters out description-only tag spam and returns rich summary fields.
    let title_search: Value = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 5,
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

    // catalog_get_item returns dependencies and collectionChildren.
    let item_detail: Value = client
        .post(format!("{base}/mcp"))
        .header(header::HOST, "catalog.example.test:8443")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 6,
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
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 7,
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

    let audits = repo.list_audit_logs(20).unwrap();
    assert!(audits.iter().any(|a| a.action == "mcp_config_update"));

    let (reloaded, _) = CatalogConfig::load_or_init(&cfg_path).unwrap();
    assert!(reloaded.mcp.enabled);
    assert_eq!(
        reloaded.mcp.server_name.as_deref(),
        Some("Custom L4D2 Catalog")
    );
    assert!(reloaded.mcp.allow_images);

    task.abort();
}

#[tokio::test]
async fn detail_returns_default_image_urls_and_get_image_follows_config_toggle() {
    use axum::routing::get;
    use base64::engine::general_purpose::STANDARD as BASE64_STD;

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

    let config: CatalogConfig = toml::from_str(&format!(
        r#"
        [admin]
        password = "{FIXTURE_ADMIN}"
        [search]
        default_source = "steam"
        [mcp]
        enabled = true
        origin = "{ORIGIN}"
        allow_images = false
    "#
    ))
    .unwrap();

    let upstream = Arc::new(MockWorkshopUpstream::new());
    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());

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
        repo,
        upstream.clone(),
    );
    state.mcp.set_allow_loopback_image_urls_for_testing(true);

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
    };

    // When allow_images = false, catalog_get_item returns previewUrl + galleryUrls without previewCount.
    let pub_detail = fixture
        .tool(None, "catalog_get_item", json!({"workshopId": "8100001"}))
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
        .tool(None, "catalog_get_item", json!({"workshopId": "8100002"}))
        .await;
    assert!(pub_untrusted["result"]["structuredContent"]["previewUrl"].is_null());
    assert_eq!(
        pub_untrusted["result"]["structuredContent"]["galleryUrls"],
        json!([])
    );
    assert_eq!(
        fixture
            .tool(None, "catalog_get_image", json!({"workshopId": "8100001"}))
            .await["error"]["code"],
        -32602
    );

    // Hot-enable allowImages via admin API.
    let enable_images = patch_current_mcp(&fixture.client, &fixture.base, FIXTURE_ADMIN)
        .await
        .json(&json!({
            "enabled": true,
            "origin": ORIGIN,
            "allowImages": true,
            "maxResults": 20,
            "maxPage": 20,
            "imageMaxBytes": 2097152
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(enable_images.status(), StatusCode::OK);

    // Explicit source="catalog" skips Steam read-through for unindexed Steam-only item.
    let catalog_only_miss = fixture
        .tool(
            None,
            "catalog_get_item",
            json!({"workshopId": "8100003", "source": "catalog"}),
        )
        .await;
    assert_eq!(
        catalog_only_miss["result"]["structuredContent"]["code"],
        "not_found"
    );
    assert_eq!(fixture.upstream.fetch_count(WorkshopId(8100003)), 0);

    let steam_detail = fixture
        .tool(
            None,
            "catalog_get_item",
            json!({"workshopId": "8100003", "source": "steam"}),
        )
        .await;
    let steam_sc = &steam_detail["result"]["structuredContent"];
    assert_eq!(steam_sc["previewUrl"], cover_url);
    assert_eq!(steam_sc["galleryUrls"], json!([gallery_url]));
    assert_eq!(steam_sc["previewCount"], 2);

    let img_by_id = fixture
        .tool(
            None,
            "catalog_get_image",
            json!({"workshopId": "8100003", "imageIndex": 0, "source": "steam"}),
        )
        .await;
    let block0 = &img_by_id["result"]["content"][0];
    assert_eq!(block0["type"], "image");
    assert_eq!(block0["mimeType"], "image/png");
    assert_eq!(block0["data"], BASE64_STD.encode(&cover_png));

    let img_by_url = fixture
        .tool(None, "catalog_get_image", json!({"url": gallery_url}))
        .await;
    let block1 = &img_by_url["result"]["content"][0];
    assert_eq!(block1["type"], "image");
    assert_eq!(block1["mimeType"], "image/png");
    assert_eq!(block1["data"], BASE64_STD.encode(&gallery_png));

    for (args, expected_code) in [
        (
            json!({"url": "https://invalid.example/ssrf.png"}),
            "invalid_arguments",
        ),
        (
            json!({"workshopId": "8100002", "imageIndex": 16}),
            "invalid_arguments",
        ),
        (
            json!({"workshopId": "8100002", "imageIndex": 0}),
            "image_not_found",
        ),
        (
            json!({"workshopId": "9999999", "imageIndex": 0}),
            "not_found",
        ),
    ] {
        let res = fixture.tool(None, "catalog_get_image", args).await;
        assert_eq!(res["result"]["structuredContent"]["code"], expected_code);
    }

    img_task.abort();
}

#[tokio::test]
async fn explicit_source_override_controls_search_detail_and_error_semantics() {
    // 1. Catalog default can be explicitly overridden to Steam (strict, no fallback).
    let catalog_default = Fixture::start(true, "catalog", false).await;
    let steam_item = serde_json::from_value(json!({
        "workshopId": "9100001",
        "title": "Steam Live Campaign",
        "status": "active",
        "source": "steam_kit",
        "fetchedAt": "2026-01-01T00:00:00Z"
    }))
    .unwrap();
    catalog_default.upstream.insert_search_page(
        SteamSearchRequest {
            query_type: QUERY_TYPE_RANKED_BY_TREND,
            file_type: MATCHING_FILE_TYPE_ITEMS,
            page: 1,
            num_per_page: 1,
            search_text: Some("Steam Live".to_owned()),
            required_tags: vec![],
            language: 0,
            days: Some(7),
            search_text_target: None,
        },
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopFetchOutcome::Found { item: steam_item }.into()],
        },
    );

    let live_override = catalog_default
        .tool(
            None,
            "catalog_search",
            json!({"query": "Steam Live", "sort": "trend", "source": "steam"}),
        )
        .await;
    let live_sc = &live_override["result"]["structuredContent"];
    assert_eq!(live_sc["source"], "steam");
    assert_eq!(live_sc["mode"], "steam");
    assert_eq!(live_sc["items"][0]["workshopId"], "9100001");

    // Local-only sorts are rejected under explicit source="steam".
    for local_sort in ["title", "updated_asc"] {
        let rejected = catalog_default
            .tool(
                None,
                "catalog_search",
                json!({"sort": local_sort, "searchSource": "steam"}),
            )
            .await;
        assert_eq!(
            rejected["result"]["structuredContent"]["code"],
            "sort_unavailable"
        );
    }

    // Invalid source value is rejected cleanly.
    let invalid = catalog_default
        .tool(
            None,
            "catalog_search",
            json!({"query": "Catalog", "source": "hybrid"}),
        )
        .await;
    assert_eq!(
        invalid["result"]["structuredContent"]["code"],
        "invalid_arguments"
    );

    // Explicit source="steam" does NOT fall back to catalog when Steam fails.
    catalog_default.upstream.set_fail_searches(true);
    let strict_err = catalog_default
        .tool(
            None,
            "catalog_search",
            json!({"query": "Catalog fixture", "sort": "subscriptions", "source": "steam"}),
        )
        .await;
    assert_eq!(
        strict_err["result"]["structuredContent"]["code"],
        "search_unavailable"
    );

    // Explicit source="steam" on catalog_get_item fails strictly when Steam GetDetails fails.
    catalog_default.upstream.set_fail_fetches(true);
    let strict_detail_err = catalog_default
        .tool(
            None,
            "catalog_get_item",
            json!({"workshopId": "9100002", "source": "steam"}),
        )
        .await;
    assert_eq!(
        strict_detail_err["result"]["structuredContent"]["code"],
        "lookup_unavailable"
    );

    // 2. Steam default can be overridden to catalog (zero Steam calls) and falls back only when source is omitted.
    let steam_default = Fixture::start(true, "steam", false).await;
    let explicit_catalog = steam_default
        .tool(
            None,
            "catalog_search",
            json!({"query": "Catalog", "sort": "title", "source": "catalog"}),
        )
        .await;
    let cat_sc = &explicit_catalog["result"]["structuredContent"];
    assert_eq!(cat_sc["source"], "catalog");
    assert_eq!(cat_sc["mode"], "catalog");
    assert_eq!(cat_sc["items"][0]["workshopId"], "5123456");
    assert!(steam_default.upstream.recorded_searches().is_empty());

    steam_default.upstream.set_fail_searches(true);
    let fallback_default = steam_default
        .tool(
            None,
            "catalog_search",
            json!({"query": "Catalog", "sort": "subscriptions"}),
        )
        .await;
    let fb_sc = &fallback_default["result"]["structuredContent"];
    assert_eq!(fb_sc["source"], "catalog");
    assert_eq!(fb_sc["mode"], "catalog-fallback");
    assert_eq!(fb_sc["items"][0]["workshopId"], "5123456");
}
