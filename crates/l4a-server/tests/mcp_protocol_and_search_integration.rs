mod common;

use axum::http::{header, StatusCode};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use common::{
    found_obs, item,
    mcp::{mcp_record, McpFixture, ORIGIN, REDIRECT, RESOURCE, VERIFIER},
};
use l4a_protocol::WorkshopId;
use l4a_server::upstream::{QUERY_TYPE_RANKED_BY_TREND, QUERY_TYPE_RANKED_BY_VOTE};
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
        let init = fixture
            .rpc(None, "initialize", json!({"protocolVersion": version, "capabilities": {}, "clientInfo": {"name": "fixture", "version": "1"}}), false)
            .await;
        assert_eq!(init.status(), StatusCode::OK);
        assert!(!init.headers().contains_key("Mcp-Session-Id"));
        assert_eq!(
            init.json::<Value>().await.unwrap()["result"]["protocolVersion"],
            version
        );
    }

    let discovery = fixture
        .rpc_ok(None, "server/discover", json!({}), true)
        .await;
    assert!(discovery["result"]["capabilities"]["tools"].is_object());

    for (token, modern) in [(None, false), (Some("arbitrary-token"), true)] {
        let resp = fixture.rpc(token, "tools/list", json!({}), modern).await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            resp.json::<Value>().await.unwrap()["result"]["tools"]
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
    assert_eq!(
        (&metadata["resource"], &metadata["authorization_servers"][0]),
        (&json!(RESOURCE), &json!(ORIGIN))
    );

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
    for (field, suffix) in [
        ("registration_endpoint", "/mcp/oauth/register"),
        ("authorization_endpoint", "/mcp/oauth/authorize"),
        ("token_endpoint", "/mcp/oauth/token"),
    ] {
        assert_eq!(auth_meta[field], format!("{ORIGIN}{suffix}"));
    }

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
        let callback = Url::parse(auth_resp.headers()[header::LOCATION].to_str().unwrap()).unwrap();
        let params: std::collections::HashMap<_, _> = callback.query_pairs().into_owned().collect();
        assert!(!params["code"].is_empty());
        assert_eq!(
            (params["iss"].as_str(), params["state"].as_str()),
            (ORIGIN, state)
        );
        if redirect_uri == redirect_with_query {
            assert_eq!(params["existing"], "1");
        }
    }

    assert_eq!(
        fixture
            .client
            .post(format!("{}/mcp/oauth/authorize", fixture.base))
            .form(&[("action", "public")])
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::METHOD_NOT_ALLOWED
    );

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
    let refreshed_access = refresh_resp.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();

    for bearer in [None, Some(access_token), Some(refreshed_access.as_str())] {
        let sc = fixture
            .tool_sc(bearer, "catalog_search", json!({"query": "#5123456"}))
            .await;
        assert_eq!(sc["items"][0]["workshopId"], "5123456");
    }
}

#[tokio::test]
async fn mcp_rejects_disallowed_hosts_and_origins() {
    let fixture = McpFixture::start(true, "catalog", false).await;
    let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}});
    for host in ["localhost", "127.0.0.1:8787", "[::1]:8787", "evil.example"] {
        assert_eq!(
            fixture.post_mcp(host, None, &body).await.status(),
            StatusCode::FORBIDDEN,
            "Host {host} should be rejected"
        );
    }
    assert_eq!(
        fixture
            .post_mcp(
                "catalog.example.test:8443",
                Some("https://evil.example"),
                &body
            )
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn catalog_default_keeps_search_local_and_steam_sorts_unavailable() {
    let fixture = McpFixture::start(true, "catalog", false).await;
    assert_eq!(
        fixture
            .tool(None, "catalog_get_image", json!({"workshopId":"5123456"}))
            .await["error"]["code"],
        -32602
    );

    let sc = fixture
        .search_sc(json!({"query":"#5123456","pageSize":100}))
        .await;
    assert_eq!(
        (&sc["pageSize"], &sc["source"], &sc["mode"]),
        (&json!(1), &json!("catalog"), &json!("catalog"))
    );
    assert_eq!(sc["items"][0]["workshopId"], "5123456");
    assert!(sc["items"][0].get("fileUrl").is_none());

    for sort in ["trend", "toprated"] {
        assert_eq!(
            fixture.search_sc(json!({"sort":sort})).await["code"],
            "sort_unavailable"
        );
    }
    assert_eq!(
        fixture
            .search_sc(json!({"query":"#5123456","sort":"trend"}))
            .await["items"][0]["workshopId"],
        "5123456"
    );
    for (target, sort) in [("title", "trend"), ("description", "toprated")] {
        let sc = fixture.search_sc(json!({"query": "https://steamcommunity.com/sharedfiles/filedetails/?id=5123456", "searchTarget": target, "sort": sort})).await;
        assert_eq!(sc["items"][0]["workshopId"], "5123456");
    }
    assert_eq!(
        fixture
            .search_sc(json!({"query": "#5123456", "searchTarget": "title", "sort": "trend"}))
            .await["code"],
        "sort_unavailable"
    );
    assert!(fixture.upstream.recorded_searches().is_empty());
    assert_eq!(fixture.upstream.fetch_count(WorkshopId(999999)), 0);
}

#[tokio::test]
async fn steam_ranking_sorts_do_not_return_local_subscription_order() {
    let fixture = McpFixture::start(true, "steam", false).await;
    fixture.upstream.set_fail_searches(true);
    assert_eq!(
        fixture.search_sc(json!({"sort":"trend"})).await["code"],
        "sort_unavailable"
    );
    assert!(!fixture.upstream.recorded_searches().is_empty());

    let fixture = McpFixture::start(true, "steam", false).await;
    let empty = fixture
        .search_sc(json!({"sort":"trend","query":"no Workshop match for this test query"}))
        .await;
    assert_eq!(
        (&empty["total"], &empty["source"], &empty["mode"]),
        (&json!(0), &json!("steam"), &json!("steam"))
    );
}

#[tokio::test]
async fn empty_steam_rankings_exclude_local_matches() {
    for (sort, query_type) in [
        ("trend", QUERY_TYPE_RANKED_BY_TREND),
        ("toprated", QUERY_TYPE_RANKED_BY_VOTE),
    ] {
        let fixture = McpFixture::start(true, "steam", false).await;
        let res = fixture
            .search_sc(json!({"query":"Catalog fixture","sort":sort}))
            .await;
        assert_eq!(res["items"], json!([]), "{sort}: {res}");
        assert_eq!(res["total"], 0, "{sort}: {res}");
        assert_eq!(res["hasMore"], false, "{sort}: {res}");
        assert_eq!(res["source"], "steam", "{sort}: {res}");
        assert_eq!(res["mode"], "steam", "{sort}: {res}");
        let reqs = fixture.upstream.recorded_searches();
        assert_eq!((reqs.len(), reqs[0].query_type), (1, query_type));
    }
}

#[tokio::test]
async fn steam_ranked_keyword_pages_exclude_local_only_matches() {
    for (sort, query_type, days) in [
        ("trend", QUERY_TYPE_RANKED_BY_TREND, Some(7)),
        ("toprated", QUERY_TYPE_RANKED_BY_VOTE, None),
    ] {
        let fixture = McpFixture::start(true, "steam", false).await;
        fixture.insert_search(
            query_type,
            1,
            "fixture",
            days,
            1,
            vec![found_obs(item(5123457, "Steam fixture"))],
        );
        fixture.insert_search(query_type, 2, "fixture", days, 1, vec![]);

        let p1 = fixture
            .search_sc(json!({"query":"fixture","sort":sort,"page":1,"pageSize":1}))
            .await;
        assert_eq!(p1["items"][0]["workshopId"], "5123457");
        assert_eq!(
            (&p1["source"], &p1["mode"]),
            (&json!("steam"), &json!("steam"))
        );

        let p2 = fixture
            .search_sc(json!({"query":"fixture","sort":sort,"page":2,"pageSize":1}))
            .await;
        assert_eq!(
            (
                &p2["items"],
                &p2["total"],
                &p2["hasMore"],
                &p2["source"],
                &p2["mode"]
            ),
            (
                &json!([]),
                &json!(1),
                &json!(false),
                &json!("steam"),
                &json!("steam")
            )
        );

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
        assert_eq!((&http["total"], &http["items"]), (&json!(1), &json!([])));
    }
}

#[tokio::test]
async fn explicit_source_override_controls_search_detail_and_error_semantics() {
    let cat = McpFixture::start(true, "catalog", false).await;
    let steam_item = mcp_record(
        json!({"workshopId":"9100001","title":"Steam Live Campaign","status":"active","source":"steam_kit","fetchedAt":"2026-01-01T00:00:00Z"}),
    );
    cat.insert_search(
        QUERY_TYPE_RANKED_BY_TREND,
        1,
        "Steam Live",
        Some(7),
        1,
        vec![found_obs(steam_item)],
    );

    let live_sc = cat
        .search_sc(json!({"query": "Steam Live", "sort": "trend", "source": "steam"}))
        .await;
    assert_eq!(
        (
            &live_sc["source"],
            &live_sc["mode"],
            &live_sc["items"][0]["workshopId"]
        ),
        (&json!("steam"), &json!("steam"), &json!("9100001"))
    );

    for local_sort in ["title", "updated_asc"] {
        assert_eq!(
            cat.search_sc(json!({"sort": local_sort, "searchSource": "steam"}))
                .await["code"],
            "sort_unavailable"
        );
    }
    assert_eq!(
        cat.search_sc(json!({"query": "Catalog", "source": "hybrid"}))
            .await["code"],
        "invalid_arguments"
    );

    cat.upstream.set_fail_searches(true);
    assert_eq!(
        cat.search_sc(
            json!({"query": "Catalog fixture", "sort": "subscriptions", "source": "steam"})
        )
        .await["code"],
        "search_unavailable"
    );

    cat.upstream.set_fail_fetches(true);
    assert_eq!(
        cat.item_sc(json!({"workshopId": "9100002", "source": "steam"}))
            .await["code"],
        "lookup_unavailable"
    );

    let steam = McpFixture::start(true, "steam", false).await;
    let cat_sc = steam
        .search_sc(json!({"query": "Catalog", "sort": "title", "source": "catalog"}))
        .await;
    assert_eq!(
        (
            &cat_sc["source"],
            &cat_sc["mode"],
            &cat_sc["items"][0]["workshopId"]
        ),
        (&json!("catalog"), &json!("catalog"), &json!("5123456"))
    );
    assert!(steam.upstream.recorded_searches().is_empty());

    steam.upstream.set_fail_searches(true);
    let fb_sc = steam
        .search_sc(json!({"query": "Catalog", "sort": "subscriptions"}))
        .await;
    assert_eq!(
        (
            &fb_sc["source"],
            &fb_sc["mode"],
            &fb_sc["items"][0]["workshopId"]
        ),
        (
            &json!("catalog"),
            &json!("catalog-fallback"),
            &json!("5123456")
        )
    );
}
