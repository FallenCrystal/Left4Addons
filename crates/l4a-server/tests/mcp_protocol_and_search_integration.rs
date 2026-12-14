mod common;

use axum::http::{header, StatusCode};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use common::mcp::{McpFixture, ORIGIN, REDIRECT, RESOURCE, VERIFIER};
use l4a_protocol::{WorkshopFetchOutcome, WorkshopId};
use l4a_server::upstream::{
    SteamSearchRequest, WorkshopQueryPage, MATCHING_FILE_TYPE_ITEMS, QUERY_TYPE_RANKED_BY_TREND,
    QUERY_TYPE_RANKED_BY_VOTE,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use url::Url;

#[tokio::test]
async fn mcp_works_without_auth_and_supports_all_protocol_versions() {
    let disabled = McpFixture::start(false, "catalog", false).await;
    assert_eq!(
        disabled
            .rpc(None, "tools/list", json!({}), false)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );

    let fixture = McpFixture::start(true, "catalog", false).await;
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
    let fixture = McpFixture::start(true, "catalog", false).await;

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
    let fixture = McpFixture::start(true, "catalog", false).await;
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
    let fixture = McpFixture::start(true, "catalog", false).await;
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
    let fixture = McpFixture::start(true, "steam", false).await;
    fixture.upstream.set_fail_searches(true);
    let fallback = fixture
        .tool(None, "catalog_search", json!({"sort":"trend"}))
        .await;
    assert_eq!(
        fallback["result"]["structuredContent"]["code"],
        "sort_unavailable"
    );
    assert!(!fixture.upstream.recorded_searches().is_empty());

    let fixture = McpFixture::start(true, "steam", false).await;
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
        let fixture = McpFixture::start(true, "steam", false).await;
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
        let fixture = McpFixture::start(true, "steam", false).await;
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
async fn explicit_source_override_controls_search_detail_and_error_semantics() {
    // 1. Catalog default can be explicitly overridden to Steam (strict, no fallback).
    let catalog_default = McpFixture::start(true, "catalog", false).await;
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
    let steam_default = McpFixture::start(true, "steam", false).await;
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
