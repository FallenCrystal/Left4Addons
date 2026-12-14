mod common;

use axum::http::{header, StatusCode};
use base64::Engine;
use common::{
    item_with,
    mcp::{admin_mcp_status, mcp_record, tiny_png, McpFixture, FIXTURE_ADMIN, ORIGIN, RESOURCE},
    spawn_test_server,
};
use l4a_protocol::{WorkshopDependency, WorkshopFetchOutcome, WorkshopFileType, WorkshopId};
use l4a_server::{
    config::{CatalogConfig, CatalogConfigStore},
    db::ServerRepo,
    upstream::MockWorkshopUpstream,
    ServerState,
};
use serde_json::json;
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

    for record in [
        item_with(7000001, "Chernobyl Chapter One", |i| {
            i.description = Some("[h1]Custom 5-map campaign[/h1]\n[b]Dark industrial atmosphere[/b] with [CN] guide.".into());
            i.creator_name = Some("MapMaker".into());
            i.file_size = Some(314572800);
            i.time_created = Some(1700000000);
            i.time_updated = Some(1700001000);
            i.subscriptions = Some(42000);
            i.favorites = Some(3200);
            i.tags = vec!["Campaigns".into(), "Co-op".into()];
            i.dependencies = vec![WorkshopDependency {
                workshop_id: WorkshopId(7000002),
                title: Some("Chernobyl Part 2".into()),
                required: true,
            }];
        }),
        item_with(7000003, "Anime Flashlight Skin", |i| {
            i.description =
                Some("Inspired by Chernobyl atmosphere, tiny texture replacement.".into());
            i.file_size = Some(45000);
            i.tags = vec!["Campaigns".into(), "Textures".into()];
        }),
        item_with(7000010, "2025 Hidden Gem Campaigns", |i| {
            i.description = Some("Hand-picked lesser-known L4D2 campaigns.".into());
            i.file_type = WorkshopFileType::Collection;
            i.collection_children = vec![WorkshopId(7000001), WorkshopId(7000002)];
            i.tags = vec!["Campaigns".into()];
        }),
    ] {
        repo.upsert_item(&record, false, true).unwrap();
    }

    let upstream = Arc::new(MockWorkshopUpstream::new());
    let server = ServerState::with_components(store, Arc::clone(&repo), upstream.clone());
    let fixture = McpFixture::start_with_state(server, upstream).await;
    let (client, base, admin) = (&fixture.client, &fixture.base, "admin-secret-password");

    for path in [
        "/mcp",
        "/.well-known/oauth-protected-resource/mcp",
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-authorization-server",
    ] {
        let resp = client
            .get(format!("{base}{path}"))
            .header(header::HOST, "catalog.example.test:8443")
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{path}");
        assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-store", "{path}");
    }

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
            .json(&json!({"enabled": true, "origin": ORIGIN, "allowImages": false, "maxResults": 20, "maxPage": 20, "imageMaxBytes": 2097152}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::PRECONDITION_REQUIRED
    );

    let status = fixture
        .patch_mcp_ok(admin, json!({"enabled": true, "origin": ORIGIN, "serverName": "My L4D2 Catalog", "allowImages": false, "maxResults": 15, "maxPage": 10, "imageMaxBytes": 2097152}))
        .await;
    assert_eq!(
        (&status["active"], &status["endpointUrl"]),
        (&json!(true), &json!(RESOURCE))
    );

    assert_eq!(
        client
            .patch(format!("{base}/api/v1/admin/config/mcp"))
            .header("x-admin-token", admin)
            .header(header::IF_MATCH, stale_revision)
            .json(&json!({"enabled": false, "allowImages": false, "maxResults": 20, "maxPage": 20, "imageMaxBytes": 2097152}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::PRECONDITION_FAILED
    );

    let init_params = json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "spec-test", "version": "1"}});
    let init_default = fixture
        .rpc_ok(None, "initialize", init_params.clone(), false)
        .await;
    assert_eq!(
        init_default["result"]["serverInfo"]["title"],
        "My L4D2 Catalog"
    );
    assert!(init_default["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("NEVER dump page 1"));

    let two_tools = fixture.rpc_ok(None, "tools/list", json!({}), false).await;
    assert_eq!(two_tools["result"]["tools"].as_array().unwrap().len(), 2);

    fixture
        .patch_mcp_ok(
            admin,
            json!({
                "enabled": true, "origin": ORIGIN, "serverName": "Custom L4D2 Catalog",
                "instructions": "Prefer 2022+ campaigns and skip classics the user already played.",
                "toolDescriptions": {
                    "catalogSearch": "Custom search spec for veteran L4D2 player.",
                    "catalogGetItem": "Custom item detail spec.",
                    "catalogGetImage": "Custom image spec."
                },
                "allowImages": true, "maxResults": 10, "maxPage": 20, "imageMaxBytes": 2097152
            }),
        )
        .await;

    let init_custom = fixture.rpc_ok(None, "initialize", init_params, false).await;
    assert_eq!(
        init_custom["result"]["instructions"],
        "Prefer 2022+ campaigns and skip classics the user already played."
    );

    let list_tools = fixture.rpc_ok(None, "tools/list", json!({}), false).await;
    let tools = list_tools["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 3);
    for (tool_name, desc) in [
        (
            "catalog_search",
            "Custom search spec for veteran L4D2 player.",
        ),
        ("catalog_get_item", "Custom item detail spec."),
        ("catalog_get_image", "Custom image spec."),
    ] {
        let tool = tools.iter().find(|t| t["name"] == tool_name).unwrap();
        assert_eq!(
            tool["inputSchema"]["properties"]["source"]["enum"],
            json!(["steam", "catalog"]),
            "{tool_name} schema should expose source override"
        );
        assert_eq!(tool["description"], desc);
    }

    let title_sc = fixture
        .search_sc(json!({"query": "Chernobyl", "searchTarget": "title"}))
        .await;
    let items = title_sc["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(
        (
            &items[0]["workshopId"],
            &items[0]["fileSize"],
            &items[0]["favorites"],
            &items[0]["timeCreated"],
            &items[0]["dependencyCount"]
        ),
        (
            &json!("7000001"),
            &json!(314572800),
            &json!(3200),
            &json!(1700000000),
            &json!(1)
        )
    );
    assert_eq!(
        items[0]["descriptionSnippet"],
        "Custom 5-map campaign Dark industrial atmosphere with [CN] guide."
    );

    let detail_sc = fixture.item_sc(json!({"workshopId": "7000001"})).await;
    assert!(detail_sc.get("descriptionSnippet").is_none());
    assert_eq!(
        (
            &detail_sc["dependencies"][0]["workshopId"],
            &detail_sc["dependencies"][0]["title"]
        ),
        (&json!("7000002"), &json!("Chernobyl Part 2"))
    );

    let col_sc = fixture.item_sc(json!({"workshopId": "7000010"})).await;
    assert_eq!(
        (
            &col_sc["collectionChildCount"],
            &col_sc["collectionChildren"]
        ),
        (&json!(2), &json!(["7000001", "7000002"]))
    );

    assert!(repo
        .list_audit_logs(20)
        .unwrap()
        .iter()
        .any(|a| a.action == "mcp_config_update"));

    let (reloaded, _) = CatalogConfig::load_or_init(&cfg_path).unwrap();
    assert!(reloaded.mcp.enabled && reloaded.mcp.allow_images);
    assert_eq!(
        reloaded.mcp.server_name.as_deref(),
        Some("Custom L4D2 Catalog")
    );
}

#[tokio::test]
async fn detail_returns_default_image_urls_and_get_image_follows_config_toggle() {
    use axum::routing::get;
    use base64::engine::general_purpose::STANDARD as BASE64_STD;

    let cover_png = tiny_png(1, 1, [20, 140, 220, 255]);
    let gallery_png = tiny_png(2, 1, [240, 80, 40, 255]);
    let (cover_resp, gallery_resp) = (cover_png.clone(), gallery_png.clone());

    let img_app = axum::Router::new()
        .route(
            "/ugc/cover.png",
            get(move || {
                let b = cover_resp.clone();
                async move { ([(header::CONTENT_TYPE, "image/png")], b) }
            }),
        )
        .route(
            "/ugc/gallery-1.png",
            get(move || {
                let b = gallery_resp.clone();
                async move { ([(header::CONTENT_TYPE, "image/png")], b) }
            }),
        );
    let (img_base, img_task) = spawn_test_server(img_app).await;

    let config: CatalogConfig = toml::from_str(&format!(
        "[admin]\npassword = \"{FIXTURE_ADMIN}\"\n[search]\ndefault_source = \"steam\"\n[mcp]\nenabled = true\norigin = \"{ORIGIN}\"\nallow_images = false\n"
    ))
    .unwrap();

    let upstream = Arc::new(MockWorkshopUpstream::new());
    let repo = Arc::new(ServerRepo::open_in_memory().unwrap());
    for val in [
        json!({
            "workshopId": "8100001", "title": "Indexed campaign", "status": "active", "source": "steam_kit",
            "previewUrl": "http://images.steamusercontent.com/ugc/8100001/COVER/",
            "previews": [
                {"url": "https://images.steamusercontent.com/ugc/8100001/COVER/", "previewType": 0},
                {"url": "http://images.steamusercontent.com/ugc/8100001/SHOT1/", "previewType": 0},
                {"url": "https://invalid.example/untrusted.png", "previewType": 0},
                {"url": "https://images.steamusercontent.com/ugc/8100001/YT/", "previewType": 1}
            ],
            "fetchedAt": "2026-01-01T00:00:00Z"
        }),
        json!({
            "workshopId": "8100002", "title": "Untrusted preview item", "status": "active", "source": "steam_kit",
            "previewUrl": "https://invalid.example/private", "fetchedAt": "2026-01-01T00:00:00Z"
        }),
    ] {
        repo.upsert_item(&mcp_record(val), false, true).unwrap();
    }

    let (cover_url, gallery_url) = (
        format!("{img_base}/ugc/cover.png"),
        format!("{img_base}/ugc/gallery-1.png"),
    );
    let steam_only_item = mcp_record(json!({
        "workshopId": "8100003", "title": "Steam live item", "status": "active", "source": "steam_kit",
        "previewUrl": cover_url, "previews": [{"url": cover_url, "previewType": 0}, {"url": gallery_url, "previewType": 0}],
        "fetchedAt": "2026-01-01T00:00:00Z"
    }));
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

    let pub_sc = fixture.item_sc(json!({"workshopId": "8100001"})).await;
    assert_eq!(
        pub_sc["previewUrl"],
        "https://images.steamusercontent.com/ugc/8100001/COVER/"
    );
    assert_eq!(
        pub_sc["galleryUrls"],
        json!(["https://images.steamusercontent.com/ugc/8100001/SHOT1/"])
    );
    assert!(pub_sc.get("previewCount").is_none());

    let pub_untrusted = fixture.item_sc(json!({"workshopId": "8100002"})).await;
    assert!(pub_untrusted["previewUrl"].is_null() && pub_untrusted["galleryUrls"] == json!([]));
    assert_eq!(
        fixture
            .tool(None, "catalog_get_image", json!({"workshopId": "8100001"}))
            .await["error"]["code"],
        -32602
    );

    fixture.patch_mcp_ok(FIXTURE_ADMIN, json!({"enabled": true, "origin": ORIGIN, "allowImages": true, "maxResults": 20, "maxPage": 20, "imageMaxBytes": 2097152})).await;

    assert_eq!(
        fixture
            .item_sc(json!({"workshopId": "8100003", "source": "catalog"}))
            .await["code"],
        "not_found"
    );
    assert_eq!(fixture.upstream.fetch_count(WorkshopId(8100003)), 0);

    let steam_sc = fixture
        .item_sc(json!({"workshopId": "8100003", "source": "steam"}))
        .await;
    assert_eq!(
        (
            &steam_sc["previewUrl"],
            &steam_sc["galleryUrls"],
            &steam_sc["previewCount"]
        ),
        (&json!(cover_url), &json!([gallery_url]), &json!(2))
    );

    for (args, expected_bytes) in [
        (
            json!({"workshopId": "8100003", "imageIndex": 0, "source": "steam"}),
            &cover_png,
        ),
        (json!({"url": gallery_url}), &gallery_png),
    ] {
        let block = &fixture.tool(None, "catalog_get_image", args).await["result"]["content"][0];
        assert_eq!(
            (&block["type"], &block["mimeType"], &block["data"]),
            (
                &json!("image"),
                &json!("image/png"),
                &json!(BASE64_STD.encode(expected_bytes))
            )
        );
    }

    for (args, code) in [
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
        assert_eq!(fixture.img_sc(args).await["code"], code);
    }
    img_task.abort();
}
