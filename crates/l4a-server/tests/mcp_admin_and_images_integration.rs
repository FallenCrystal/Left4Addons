mod common;

use axum::http::{header, StatusCode};
use base64::Engine;
use common::{
    mcp::{
        admin_mcp_status, patch_current_mcp, tiny_png, McpFixture, FIXTURE_ADMIN, ORIGIN, RESOURCE,
    },
    spawn_test_server,
};
use l4a_protocol::{WorkshopFetchOutcome, WorkshopId};
use l4a_server::{
    config::{CatalogConfig, CatalogConfigStore},
    db::ServerRepo,
    upstream::MockWorkshopUpstream,
    ServerState,
};
use serde_json::{json, Value};
use std::sync::Arc;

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

    let upstream = Arc::new(MockWorkshopUpstream::new());
    let server = ServerState::with_components(store, Arc::clone(&repo), upstream.clone());
    let fixture = McpFixture::start_with_state(server, upstream).await;
    let client = &fixture.client;
    let base = &fixture.base;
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
    let before = admin_mcp_status(client, base, admin).await;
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

    let enable_resp = patch_current_mcp(client, base, admin)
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
    let custom_resp = patch_current_mcp(client, base, admin)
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
}

#[tokio::test]
async fn detail_returns_default_image_urls_and_get_image_follows_config_toggle() {
    use axum::routing::get;
    use base64::engine::general_purpose::STANDARD as BASE64_STD;

    let cover_png = tiny_png(1, 1, [20, 140, 220, 255]);
    let gallery_png = tiny_png(2, 1, [240, 80, 40, 255]);
    let cover_resp = cover_png.clone();
    let gallery_resp = gallery_png.clone();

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
    let (img_base, img_task) = spawn_test_server(img_app).await;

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

    let fixture = McpFixture::start_with_state(state, upstream).await;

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
