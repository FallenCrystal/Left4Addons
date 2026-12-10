use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use chrono::Utc;
use http_body_util::BodyExt;
use l4a_core::mirror::MirrorRouter;
use l4a_core::workshop::{CatalogBackendProvider, WorkshopProvider};
use l4a_protocol::{
    AdminItemDetailResponse, AdminLoginResponse, AdminSessionInfo, BatchItemsResponse,
    CatalogOverviewResponse, CatalogSyncStatus, MetadataSource, SearchQuery, SearchResponse,
    SteamAuthFlowState, SteamAuthFlowStatus, SteamAuthMode, WorkshopDependency,
    WorkshopFetchOutcome, WorkshopFileType, WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
    WorkshopPreview,
};
use l4a_server::{
    build_router,
    config::{CatalogConfig, CatalogConfigStore},
    db::ServerRepo,
    upstream::{
        MockWorkshopUpstream, SteamSearchRequest, SteamSearchTarget, WorkshopObservation,
        WorkshopQueryPage, MATCHING_FILE_TYPE_COLLECTIONS, MATCHING_FILE_TYPE_ITEMS,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE, QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        QUERY_TYPE_RANKED_BY_TEXT_SEARCH, QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
        QUERY_TYPE_RANKED_BY_TREND, QUERY_TYPE_RANKED_BY_VOTE,
    },
    ServerState,
};
use serde_json::json;
use std::sync::Arc;
use tokio::net::TcpListener;
use tower::ServiceExt;

async fn raw_request(
    app: &axum::Router,
    method: &str,
    uri: &str,
    headers: Vec<(&str, &str)>,
    body: Option<serde_json::Value>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut builder = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        builder = builder.header(k, v);
    }
    let req = if let Some(val) = body {
        builder
            .header("content-type", "application/json")
            .body(Body::from(serde_json::to_vec(&val).unwrap()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };

    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let resp_headers = resp.headers().clone();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    (status, resp_headers, bytes)
}

async fn json_request(
    app: &axum::Router,
    method: &str,
    uri: &str,
    headers: Vec<(&str, &str)>,
    body: Option<serde_json::Value>,
) -> (StatusCode, Vec<u8>) {
    let (status, _, bytes) = raw_request(app, method, uri, headers, body).await;
    (status, bytes)
}

fn sample_item(id: u64, title: &str, updated: i64, file_url: Option<&str>) -> WorkshopItemRecord {
    WorkshopItemRecord {
        workshop_id: WorkshopId(id),
        file_type: WorkshopFileType::Item,
        status: WorkshopItemStatus::Active,
        title: title.to_string(),
        description: Some(format!("Description for {title} 100%")),
        creator_steam_id: Some("76561198000000123".to_string()),
        creator_name: Some("Mapper".to_string()),
        preview_url: Some(format!(
            "https://cdn.steamusercontent.com/ugc/{id}_cover.jpg"
        )),
        previews: vec![WorkshopPreview {
            preview_id: Some(format!("p_{id}")),
            url: Some(format!(
                "https://cdn.steamusercontent.com/ugc/{id}_shot1.jpg"
            )),
            youtube_video_id: None,
            preview_type: 0,
        }],
        file_url: file_url.map(str::to_owned),
        file_size: Some(1024 * 1024),
        time_created: Some(1_700_000_000),
        time_updated: Some(updated),
        tags: vec!["Campaigns".to_string(), "Maps".to_string()],
        dependencies: Vec::new(),
        collection_children: Vec::new(),
        subscriptions: Some(500),
        favorites: Some(50),
        source: MetadataSource::SteamKit,
        fetched_at: Utc::now(),
    }
}

#[tokio::test]
async fn search_items_supports_catalog_sorts_and_title_relevance() {
    let state = ServerState::in_memory("test-admin-password").unwrap();
    for (id, title, description, created, updated, subscriptions) in [
        (9001, "MISSION_", None, Some(6), Some(20), None),
        (9002, "mission_ Zulu", None, Some(60), Some(50), Some(8)),
        (9003, "Mission_ alpha", None, Some(60), Some(10), Some(8)),
        (
            9004,
            "An earlier Mission_ text",
            None,
            Some(30),
            Some(50),
            Some(100),
        ),
        (
            9005,
            "Beta",
            Some("A mission_ in the description"),
            None,
            Some(100),
            Some(100),
        ),
        (
            9006,
            "beta",
            Some("A mission_ in the description"),
            Some(30),
            None,
            Some(100),
        ),
        (9007, "MissionX", None, Some(99), Some(75), Some(1)),
    ] {
        state
            .repo
            .upsert_item(
                &WorkshopItemRecord {
                    workshop_id: WorkshopId(id),
                    file_type: WorkshopFileType::Item,
                    status: WorkshopItemStatus::Active,
                    title: title.into(),
                    description: description.map(str::to_owned),
                    creator_steam_id: None,
                    creator_name: None,
                    preview_url: None,
                    previews: vec![],
                    file_url: None,
                    file_size: None,
                    time_created: created,
                    time_updated: updated,
                    tags: vec!["Campaign".into()],
                    dependencies: vec![],
                    collection_children: vec![],
                    subscriptions,
                    favorites: None,
                    source: MetadataSource::AdminOverride,
                    fetched_at: Utc::now(),
                },
                true,
                false,
            )
            .unwrap();
    }
    let app = build_router(state);
    let search = async |params: &str| {
        let (status, bytes) = json_request(
            &app,
            "GET",
            &format!("/api/v1/items/search{params}"),
            vec![],
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{params}");
        let response: SearchResponse = serde_json::from_slice(&bytes).unwrap();
        let ids: Vec<_> = response
            .items
            .iter()
            .map(|item| item.workshop_id.0)
            .collect();
        (response.total, ids)
    };

    for (params, expected) in [
        (
            "?sort=updated_asc",
            [9006, 9003, 9001, 9002, 9004, 9007, 9005],
        ),
        ("?sort=title", [9004, 9005, 9006, 9001, 9003, 9002, 9007]),
        (
            "?sort=subscriptions",
            [9004, 9005, 9006, 9002, 9003, 9007, 9001],
        ),
        ("?sort=newest", [9007, 9003, 9002, 9006, 9004, 9001, 9005]),
        ("?sort=updated", [9005, 9007, 9004, 9002, 9001, 9003, 9006]),
        ("", [9005, 9004, 9006, 9002, 9003, 9007, 9001]),
    ] {
        assert_eq!(search(params).await, (7, expected.to_vec()), "{params}");
    }
    for params in ["?q=%20MiSSIon_%20", "?q=mission_&sort=relevance"] {
        assert_eq!(search(params).await, (4, vec![9001, 9002, 9003, 9004]));
    }
    for (sort, expected) in [
        ("relevance", [9001, 9002, 9003, 9004]),
        ("updated", [9004, 9002, 9001, 9003]),
        ("updated_asc", [9003, 9001, 9002, 9004]),
        ("title", [9004, 9001, 9003, 9002]),
        ("subscriptions", [9004, 9002, 9003, 9001]),
        ("newest", [9003, 9002, 9004, 9001]),
    ] {
        for (page, items) in [(1, &expected[..2]), (2, &expected[2..]), (3, &[][..])] {
            let params = format!("?q=mission_&sort={sort}&page={page}&pageSize=2");
            assert_eq!(search(&params).await, (4, items.to_vec()), "{params}");
        }
    }
    assert_eq!(
        search("?q=in%20the%20description").await,
        (2, vec![9005, 9006])
    );
}

#[tokio::test]
async fn search_keeps_camel_case_aliases_and_validates_polyphonic_readings() {
    let state = ServerState::in_memory("test-admin-password").unwrap();
    for (id, title, description) in [
        (41, "[L4D2] Left4Dead2Remastered", None),
        (42, "Fixture A", Some("[b]DayBreak[/b]")),
        (43, "Fixture B", Some("NightOfTheLivingDead2Remastered")),
        (44, "银行行长", None),
        (45, "银行转账", None),
        (46, "银行 行长", None),
    ] {
        let mut item = sample_item(id, title, 100, None);
        item.description = description.map(str::to_owned);
        state.repo.upsert_item(&item, false, false).unwrap();
    }
    let app = build_router(state);

    for (query, id) in [
        ("Left4Dead2Remastered", 41),
        ("left4dead2remastered", 41),
        ("left4dead2remaster", 41),
        ("DayBreak", 42),
        ("daybreak", 42),
        ("nightofthelivingdead2remastered", 43),
        ("yinhanghangzhang", 44),
        ("yin+hang+hang+zhang", 44),
    ] {
        let params = format!("q={query}");
        assert_eq!(
            search_result_ids(&app, &params).await,
            (1, vec![id]),
            "{query}"
        );
    }
}

#[tokio::test]
async fn description_fallback_checks_only_visible_text() {
    let state = ServerState::in_memory("test-admin-password").unwrap();
    for (id, title, description) in [
        (
            41,
            "Fixture A",
            Some("[img]HtTpS://example.test/mixedcasefilename.png\n[b]Still visible[/b] mission [url=https://example.test/mission_backup?x=%21]Read more[/url] Steam://url/CommunityFilePage/123456"),
        ),
        (42, "Fixture B", Some("Visible mission_ text, 80％ complete")),
        (43, "Download 100％", None),
    ] {
        let mut item = sample_item(id, title, 100, None);
        item.description = description.map(str::to_owned);
        if id == 42 {
            item.tags.push("Description only".into());
        }
        state.repo.upsert_item(&item, false, false).unwrap();
    }
    let app = build_router(state);
    for (params, expected) in [
        ("q=still+visible", vec![41]),
        ("q=read+more", vec![41]),
        ("q=mission_", vec![42]),
        ("q=_", vec![42]),
        ("q=mixedcasefilename", vec![]),
        ("q=123456", vec![]),
        ("q=%25", vec![43]),
        ("q=%EF%BC%85", vec![43]),
        ("q=%EF%BC%85&tag=DESCRIPTION+ONLY", vec![42]),
    ] {
        let total = expected.len() as u64;
        assert_eq!(
            search_result_ids(&app, params).await,
            (total, expected),
            "{params}"
        );
    }
}

#[tokio::test]
async fn workshop_links_are_exact_and_numeric_search_merges_distinct_candidates() {
    let state = ServerState::in_memory("test-admin-password").unwrap();
    for (id, title) in [(42, "Fixture 42"), (421, "Fixture A"), (88, "Another 42")] {
        let mut item = sample_item(id, title, 100, None);
        item.description = None;
        state.repo.upsert_item(&item, false, false).unwrap();
    }
    let app = build_router(state);

    for link in [
        "steam://url/CommunityFilePage/42",
        "https://steamcommunity.com/sharedfiles/filedetails/?searchtext=fixture&id=42",
        "https://steamcommunity.com/workshop/filedetails/?id=42",
    ] {
        let params = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("q", link)
            .finish();
        assert_eq!(search_result_ids(&app, &params).await, (1, vec![42]));
        assert_eq!(
            search_result_ids(&app, &format!("{params}&page=2")).await,
            (1, vec![])
        );
        assert_eq!(
            search_result_ids(&app, &format!("{params}&tag=Missing")).await,
            (0, vec![])
        );
    }
    for invalid in [
        "https://steamcommunity.com/groups/example?id=42",
        "https://example.test/steamcommunity.com/sharedfiles/filedetails/?id=42",
        "https://steamcommunity.com/sharedfiles/filedetails/?id=42extra",
    ] {
        let params = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("q", invalid)
            .finish();
        assert_eq!(
            search_result_ids(&app, &params).await,
            (0, vec![]),
            "{invalid}"
        );
    }
    assert_eq!(
        search_result_ids(&app, "q=42").await,
        (3, vec![42, 88, 421])
    );
    assert_eq!(search_result_ids(&app, "q=%2300042").await, (1, vec![42]));
}

async fn search_result_ids(app: &axum::Router, params: &str) -> (u64, Vec<u64>) {
    let (status, bytes) = json_request(
        app,
        "GET",
        &format!("/api/v1/items/search?{params}"),
        vec![],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{params}");
    let response: SearchResponse = serde_json::from_slice(&bytes).unwrap();
    let ids = response
        .items
        .iter()
        .map(|item| item.workshop_id.0)
        .collect();
    (response.total, ids)
}

#[tokio::test]
async fn search_handles_spaceless_compounds_pinyin_and_avoids_description_noise() {
    let state = ServerState::in_memory("test-admin-password").unwrap();
    let insert = |id: u64,
                  title: &str,
                  creator: Option<&str>,
                  desc: Option<&str>,
                  tags: &[&str],
                  subs: u64| {
        let mut item = sample_item(id, title, 1_700_000_000 + id as i64, None);
        item.creator_name = creator.map(str::to_owned);
        item.description = desc.map(str::to_owned);
        item.tags = tags.iter().map(|t| (*t).to_string()).collect();
        item.subscriptions = Some(subs);
        state.repo.upsert_item(&item, false, false).unwrap();
    };

    insert(
        2750097524,
        "Day Break v2",
        Some("Hoangzp"),
        Some("Re upload the light and old version map"),
        &["Campaigns", "Co-op"],
        36_450,
    );
    insert(
        3761588869,
        "Paradise of Doom (Part 1)",
        Some("Honest"),
        Some("Samples: Dannbo: Daybreak Sand Texture"),
        &["Campaigns", "Co-op"],
        34_607,
    );
    insert(
        990001,
        "Friday Breaking",
        Some("Tester"),
        None,
        &["Campaigns"],
        50_000,
    );
    for part in 1..=6u64 {
        let desc = if part == 1 {
            Some("[h2]Maps[/h2] [*]Residential (earlydays1.bsp)")
        } else {
            Some("[b]Necessary content for [url=https://steamcommunity.com/sharedfiles/filedetails/?id=3560883926]this campaign[/url][/b]")
        };
        insert(
            3560883920 + part,
            &format!("Early Days PART {part}/6"),
            Some("perfect_buddy"),
            desc,
            &["Campaigns", "Co-op"],
            46_600 - part * 100,
        );
    }
    insert(
        3832010631,
        "L4D2 - Custom Campaigns: Extended Subtitles",
        Some("Random"),
        Some("Supported: Prague • Early Days • Hell Ride"),
        &["UI", "Scripts"],
        84,
    );
    insert(
        2396847377,
        "广州增城 （Zengcheng）Lv8.06",
        Some("长远的梦"),
        Some("zc1_m1\nzc1_m2\nroutes of Zengcheng"),
        &["Campaigns", "Single Player", "Co-op"],
        1_577_877,
    );
    insert(
        2802325803,
        "宜昌市V5.01",
        Some("JohNny.R"),
        Some("图内含有止痛药及M60和女巫MOD"),
        &["Campaigns", "Co-op"],
        107_136,
    );
    insert(
        3578078027,
        "宜昌市2(YiChangCity2) V1.2 Part1/2",
        Some("JohNny.R"),
        Some("宜昌市续集（另外有个叫tom汤姆的家伙冒充增城作者，希望大家擦亮眼睛！）"),
        &["Campaigns", "Co-op"],
        55_495,
    );
    insert(
        3756711360,
        "Pearl River Rage v1.0",
        Some("5号停机坪"),
        Some("The map scenes are based on Liwan District and Haizhou District, Guangzhou."),
        &["Campaigns", "Co-op"],
        105_818,
    );
    insert(
        3087112386,
        "【Punishing: Gray Raven】曲·启明·泛用式替换Nick",
        Some("热油糕手"),
        Some("本模型素材的最终版权归【广州库洛科技有限公司】所有\nThe final copyright of this model material belongs to Guangzhou Kuluo Technology Co., Ltd"),
        &["Survivors", "Nick"],
        3_168,
    );
    insert(
        3115675033,
        "NanningCity V1.16.1",
        Some("HerobrineAce"),
        Some("南宁市战役地图"),
        &["Campaigns", "Co-op"],
        544_522,
    );

    let app = build_router(state);
    let search_ids = async |params: &str| {
        let (status, bytes) = json_request(
            &app,
            "GET",
            &format!("/api/v1/items/search?{params}"),
            vec![],
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{params}");
        let response: SearchResponse = serde_json::from_slice(&bytes).unwrap();
        let ids: Vec<u64> = response.items.iter().map(|i| i.workshop_id.0).collect();
        (response.total, ids)
    };

    // DayBreak & lowercase daybreak find Day Break v2 and exclude Paradise of Doom & Friday Breaking
    for q in ["q=DayBreak", "q=daybreak", "q=Day%20Break", "q=day_break"] {
        assert_eq!(search_ids(q).await, (1, vec![2750097524]), "{q}");
    }

    // EarlyDays & lowercase earlydays find all 6 parts and exclude Extended Subtitles
    let expected_early: Vec<u64> = (1..=6).map(|p| 3560883920 + p).collect();
    for q in ["q=EarlyDays", "q=earlydays", "q=Early%20Days"] {
        assert_eq!(search_ids(q).await, (6, expected_early.clone()), "{q}");
    }

    // 增城 / zengcheng find 广州增城 without pulling in 宜昌市2 from description rant
    for q in ["q=zengcheng", "q=%E5%A2%9E%E5%9F%8E"] {
        assert_eq!(search_ids(q).await, (1, vec![2396847377]), "{q}");
    }

    // 广州 / guangzhou / guang zhou find 广州增城 without pulling in Pearl River Rage or Kuro models
    for q in [
        "q=%E5%B9%BF%E5%B7%9E",
        "q=guangzhou",
        "q=guang%20zhou",
        "q=guangzhouzengcheng",
    ] {
        assert_eq!(search_ids(q).await, (1, vec![2396847377]), "{q}");
    }

    // Explicit Survivors tag with 广州 falls back to description and finds the survivor model
    assert_eq!(
        search_ids("q=%E5%B9%BF%E5%B7%9E&tag=Survivors").await,
        (1, vec![3087112386])
    );

    // yichang finds both 宜昌市2 (direct title) and 宜昌市V5.01 (pinyin title)
    assert_eq!(
        search_ids("q=yichang").await,
        (2, vec![3578078027, 2802325803])
    );

    // Description fallback still works when primary fields have zero hits (map code, city in desc, company)
    assert_eq!(search_ids("q=zc1_m1").await, (1, vec![2396847377]));
    assert_eq!(
        search_ids("q=Liwan%20District").await,
        (1, vec![3756711360])
    );
    assert_eq!(
        search_ids("q=%E5%8D%97%E5%AE%81").await,
        (1, vec![3115675033])
    );
    assert_eq!(
        search_ids("q=%E5%BA%93%E6%B4%9B").await,
        (1, vec![3087112386])
    );

    // Creator search & Steam URL direct search
    assert_eq!(
        search_ids("q=%E9%95%BF%E8%BF%9C%E7%9A%84%E6%A2%A6").await,
        (1, vec![2396847377])
    );
    assert_eq!(
        search_ids(
            "q=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D2396847377"
        )
        .await,
        (1, vec![2396847377])
    );
}

#[tokio::test]
async fn read_through_ttl_force_refresh_and_stale_fallback_keep_file_url_fresh() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let mut v1 = sample_item(
        1001,
        "Chernobyl Chapter One",
        1000,
        Some("https://cdn.steamusercontent.com/ugc/1001_v1.vpk"),
    );
    v1.dependencies = vec![WorkshopDependency {
        workshop_id: WorkshopId(2001),
        title: None,
        required: true,
    }];
    upstream.insert_item(v1);

    let state = ServerState::in_memory_with_upstream("admin-secret-123", upstream.clone()).unwrap();
    let app = build_router(state.clone());

    // 1. First batch request triggers read-through fetch from SteamKit CM
    let (status, bytes) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(json!({ "ids": ["1001"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let batch: BatchItemsResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(batch.items.len(), 1);
    assert_eq!(
        batch.items[0].file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/1001_v1.vpk")
    );
    assert_eq!(batch.items[0].previews.len(), 1);
    assert_eq!(batch.items[0].dependencies.len(), 1);
    assert_eq!(batch.items[0].source, MetadataSource::CatalogServer);
    assert_eq!(upstream.fetch_count(WorkshopId(1001)), 1);

    // 2. Addon updates on Steam Workshop with a new CDN file_url
    let v2 = sample_item(
        1001,
        "Chernobyl Chapter One",
        2000,
        Some("https://cdn.steamusercontent.com/ugc/1001_v2.vpk"),
    );
    upstream.insert_item(v2);

    // Within TTL without forceRefresh, cached snapshot is served without hitting Steam CM
    let (status, bytes) = json_request(&app, "GET", "/api/v1/items/1001", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let cached_item: WorkshopItemRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        cached_item.file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/1001_v1.vpk")
    );
    assert_eq!(upstream.fetch_count(WorkshopId(1001)), 1);

    // 3. Explicit ?refresh=true refreshes from Steam CM and updates file_url + revision history
    let (status, bytes) =
        json_request(&app, "GET", "/api/v1/items/1001?refresh=true", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let refreshed_item: WorkshopItemRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        refreshed_item.file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/1001_v2.vpk")
    );
    assert_eq!(refreshed_item.time_updated, Some(2000));
    assert_eq!(upstream.fetch_count(WorkshopId(1001)), 2);
    assert_eq!(
        state.repo.list_revisions(WorkshopId(1001)).unwrap().len(),
        2
    );

    // 4. If Steam CM becomes temporarily unreachable, non-forced reads gracefully serve cached data
    upstream.set_fail_fetches(true);
    let (status, bytes) = json_request(&app, "GET", "/api/v1/items/1001", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let fallback_item: WorkshopItemRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        fallback_item.file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/1001_v2.vpk")
    );
}

#[tokio::test]
async fn tombstone_preserves_history_without_polluting_db_and_respects_admin_override() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let mut item = sample_item(
        3001,
        "Classic Survival Map",
        1500,
        Some("https://cdn.steamusercontent.com/ugc/3001.vpk"),
    );
    item.dependencies = vec![WorkshopDependency {
        workshop_id: WorkshopId(3002),
        title: Some("Shared Textures".into()),
        required: true,
    }];
    upstream.insert_item(item);

    let state =
        ServerState::in_memory_with_upstream("strong-admin-pass", upstream.clone()).unwrap();
    let app = build_router(state.clone());

    // Populate #3001 into cache
    let (status, _) = json_request(&app, "GET", "/api/v1/items/3001", vec![], None).await;
    assert_eq!(status, StatusCode::OK);

    // Upstream removes #3001 (result = 9)
    upstream.insert_outcome(
        WorkshopId(3001),
        WorkshopFetchOutcome::Removed {
            workshop_id: WorkshopId(3001),
            source: MetadataSource::SteamKit,
            observed_at: Utc::now(),
            reason: Some("Steam CM result=9".into()),
        },
    );

    // Admin refreshes #3001 -> turns into tombstone preserving title, previews, and dependencies!
    let admin_hdr = vec![("X-Admin-Token", "strong-admin-pass")];
    let (status, bytes) = json_request(
        &app,
        "POST",
        "/api/v1/admin/items/3001/refresh",
        admin_hdr.clone(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let detail: AdminItemDetailResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(detail.item.status, WorkshopItemStatus::Removed);
    assert!(detail.item.file_url.is_none());
    assert!(detail.removed_at.is_some());
    assert_eq!(detail.item.title, "Classic Survival Map");
    assert_eq!(detail.item.previews.len(), 1);
    assert_eq!(detail.item.dependencies.len(), 1);
    assert_eq!(detail.item.dependencies[0].workshop_id, WorkshopId(3002));

    // Querying a never-cached non-existent ID (#9999999) returns 404 on GET and negative-cached Removed on batch without polluting DB
    let (status, _) = json_request(&app, "GET", "/api/v1/items/9999999", vec![], None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(state.repo.stats().unwrap().total_items, 1);

    let (status, bytes) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(json!({ "ids": ["9999999"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let neg_batch: BatchItemsResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(neg_batch.items.len(), 1);
    assert_eq!(neg_batch.items[0].status, WorkshopItemStatus::Removed);
    assert_eq!(upstream.fetch_count(WorkshopId(9999999)), 1);
    assert_eq!(state.repo.stats().unwrap().total_items, 1);

    // Admin overrides #3001 with custom mirror file_url and Active status
    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/admin/items/3001/override",
        admin_hdr.clone(),
        Some(json!({
            "status": "active",
            "fileUrl": "https://mirror.example.com/archive/3001.vpk",
            "reason": "Restored via archive mirror"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Refresh while locked returns 409 Conflict and upstream sync does not overwrite it
    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/admin/items/3001/refresh",
        admin_hdr.clone(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Clearing override unlocks item and re-syncs upstream status
    let (status, bytes) = json_request(
        &app,
        "DELETE",
        "/api/v1/admin/items/3001/override",
        admin_hdr,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let unlocked: AdminItemDetailResponse = serde_json::from_slice(&bytes).unwrap();
    assert!(!unlocked.is_admin_override);
    assert_eq!(unlocked.item.status, WorkshopItemStatus::Removed);
}

#[tokio::test]
async fn collection_auto_hydration_and_catalog_backend_provider_roundtrip() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let mut col = sample_item(5000, "Friday Coop Collection", 3000, None);
    col.file_type = WorkshopFileType::Collection;
    col.collection_children = vec![WorkshopId(5001), WorkshopId(5002)];
    upstream.insert_item(col);
    upstream.insert_item(sample_item(
        5001,
        "Member Addon One",
        3001,
        Some("https://cdn.steamusercontent.com/ugc/5001.vpk"),
    ));
    upstream.insert_item(sample_item(
        5002,
        "Member Addon Two",
        3002,
        Some("https://cdn.steamusercontent.com/ugc/5002.vpk"),
    ));

    let state = ServerState::in_memory_with_upstream("admin-key-123", upstream).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = build_router(state);
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let provider =
        CatalogBackendProvider::new(format!("http://{addr}"), Arc::new(MirrorRouter::empty()));

    // Fetching collection automatically read-through fetches both the collection and its child items
    let fetched_col = provider.fetch_collection(WorkshopId(5000)).await.unwrap();
    assert_eq!(fetched_col.title.as_deref(), Some("Friday Coop Collection"));
    assert_eq!(
        fetched_col.child_ids,
        vec![WorkshopId(5001), WorkshopId(5002)]
    );
    assert_eq!(fetched_col.items.len(), 2);
    assert!(fetched_col
        .items
        .iter()
        .all(|item| item.source == MetadataSource::CatalogServer));
    assert_eq!(
        fetched_col.items[0].file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/5001.vpk")
    );

    // Fetching normal item via /collections/{id} returns 404
    assert!(provider.fetch_collection(WorkshopId(5001)).await.is_err());
}

#[tokio::test]
async fn admin_session_toml_config_incremental_backfill_and_steam_auth_flows_work() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("catalog.toml");
    let db_path = dir.path().join("catalog.db");

    // 1. First run auto-generates catalog.toml with strong random admin password
    let (mut cfg, created) = CatalogConfig::load_or_init(&config_path).unwrap();
    assert!(created);
    assert!(config_path.is_file());
    assert!(cfg.admin.password.starts_with("cat_"));
    cfg.server.db_path = db_path;
    cfg.save_to(&config_path).unwrap();

    let (reloaded, created_again) = CatalogConfig::load_or_init(&config_path).unwrap();
    assert!(!created_again);
    let initial_password = reloaded.admin.password.clone();

    let upstream = Arc::new(MockWorkshopUpstream::new());
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 2,
            next_cursor: None,
            outcomes: vec![
                WorkshopFetchOutcome::Found {
                    item: sample_item(
                        7001,
                        "Updated Map A",
                        5500,
                        Some("https://cdn.steamusercontent.com/ugc/7001.vpk"),
                    ),
                }
                .into(),
                WorkshopFetchOutcome::Found {
                    item: sample_item(
                        7002,
                        "Updated Map B",
                        5400,
                        Some("https://cdn.steamusercontent.com/ugc/7002.vpk"),
                    ),
                }
                .into(),
            ],
        },
    );
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 2,
            next_cursor: Some("cursor_page_2".into()),
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: sample_item(
                    7003,
                    "Backfill Item",
                    4000,
                    Some("https://cdn.steamusercontent.com/ugc/7003.vpk"),
                ),
            }
            .into()],
        },
    );

    let store = Arc::new(CatalogConfigStore::new(Some(config_path.clone()), reloaded));
    let repo = Arc::new(ServerRepo::open(&store.get().server.db_path).unwrap());
    let state = ServerState::with_components(store.clone(), repo, upstream);
    let app = build_router(state.clone());

    // 2. Admin UI HTML and empty-password 503 security check
    let (status, _, html) = raw_request(&app, "GET", "/admin/", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&html).contains("Left4Addons Catalog Console"));

    let empty_app = build_router(ServerState::in_memory("").unwrap());
    let (status, _) = json_request(&empty_app, "GET", "/api/v1/admin/stats", vec![], None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);

    // 3. Login via /api/v1/admin/auth/login sets HttpOnly cookie and authenticates subsequent Cookie requests
    let (status, login_headers, login_bytes) = raw_request(
        &app,
        "POST",
        "/api/v1/admin/auth/login",
        vec![],
        Some(json!({ "username": "admin", "password": initial_password })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let login_resp: AdminLoginResponse = serde_json::from_slice(&login_bytes).unwrap();
    let set_cookie = login_headers
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("; Secure"));
    let cookie_pair = set_cookie.split(';').next().unwrap();

    let (status, me_bytes) = json_request(
        &app,
        "GET",
        "/api/v1/admin/auth/me",
        vec![("Cookie", cookie_pair)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let me: AdminSessionInfo = serde_json::from_slice(&me_bytes).unwrap();
    assert!(me.authenticated);
    assert_eq!(me.username.as_deref(), Some("admin"));

    let csrf_token = me.csrf_token.as_deref().unwrap();
    let cookie_write = vec![("Cookie", cookie_pair), ("X-L4A-CSRF", csrf_token)];
    for headers in [
        vec![("Cookie", cookie_pair)],
        vec![("Cookie", cookie_pair), ("X-L4A-CSRF", "wrong-token")],
    ] {
        let (status, _) =
            json_request(&app, "POST", "/api/v1/admin/sync/trigger", headers, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    // 4. Update sync config & trigger incremental + backfill sync
    let bearer = format!("Bearer {}", login_resp.token);
    let mut sync_patch = json!({
        "enableReadThrough": true,
        "itemTtlSecs": 600,
        "listingRecheckTtlSecs": 3600,
        "enableIncrementalSync": true,
        "incrementalIntervalSecs": 120,
        "incrementalPagesPerTick": 2,
        "enableBackfill": true,
        "backfillIntervalSecs": 10,
        "backfillBatchSize": 25
    });
    let (status, bytes) = json_request(
        &app,
        "PATCH",
        "/api/v1/admin/config/sync",
        vec![("Authorization", &bearer)],
        Some(sync_patch.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let updated: CatalogSyncStatus = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(updated.config.listing_recheck_ttl_secs, 3_600);

    sync_patch
        .as_object_mut()
        .unwrap()
        .remove("listingRecheckTtlSecs");
    sync_patch["incrementalIntervalSecs"] = json!(150);
    let (status, bytes) = json_request(
        &app,
        "PATCH",
        "/api/v1/admin/config/sync",
        vec![("Authorization", &bearer)],
        Some(sync_patch),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let updated: CatalogSyncStatus = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(updated.config.incremental_interval_secs, 150);
    assert_eq!(updated.config.listing_recheck_ttl_secs, 3_600);

    let (status, sync_bytes) = json_request(
        &app,
        "POST",
        "/api/v1/admin/sync/trigger",
        cookie_write.clone(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let sync_status: CatalogSyncStatus = serde_json::from_slice(&sync_bytes).unwrap();
    assert_eq!(sync_status.last_incremental_upserted, 2);
    assert_eq!(sync_status.high_water_time_updated, Some(5500));

    let bf_count = state.sync.run_backfill_step_once().await.unwrap();
    assert_eq!(bf_count, 1);

    let (status, ov_bytes) = json_request(
        &app,
        "GET",
        "/api/v1/admin/overview",
        vec![("Cookie", cookie_pair)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let overview: CatalogOverviewResponse = serde_json::from_slice(&ov_bytes).unwrap();
    assert_eq!(overview.stats.total_items, 3);
    assert_eq!(
        overview.sync.backfill_cursor.as_deref(),
        Some("cursor_page_2")
    );
    assert_eq!(overview.sync.backfill_synced_total, 1);

    // 5. SteamKit CM QR & Credentials + Guard auth flows
    let (status, qr_bytes) = json_request(
        &app,
        "POST",
        "/api/v1/admin/steam/auth/qr/start",
        cookie_write.clone(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let qr_flow: SteamAuthFlowStatus = serde_json::from_slice(&qr_bytes).unwrap();
    assert_eq!(qr_flow.state, SteamAuthFlowState::WaitingForScan);
    assert!(qr_flow.qr_svg.as_deref().unwrap().contains("<svg"));

    let (status, cred_bytes) = json_request(
        &app,
        "POST",
        "/api/v1/admin/steam/auth/credentials",
        cookie_write.clone(),
        Some(json!({ "accountName": "valve_bot", "password": "secret" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let cred_flow: SteamAuthFlowStatus = serde_json::from_slice(&cred_bytes).unwrap();
    assert_eq!(cred_flow.state, SteamAuthFlowState::WaitingForCode);

    let (status, guard_bytes) = json_request(
        &app,
        "POST",
        "/api/v1/admin/steam/auth/guard",
        cookie_write.clone(),
        Some(json!({ "flowId": cred_flow.flow_id, "code": "A1B2C" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let guard_done: SteamAuthFlowStatus = serde_json::from_slice(&guard_bytes).unwrap();
    assert_eq!(guard_done.state, SteamAuthFlowState::Succeeded);
    assert_eq!(state.upstream.status().await.mode, SteamAuthMode::Account);

    // 6. Change admin password and verify persistence in catalog.toml on disk
    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/admin/auth/password",
        cookie_write.clone(),
        Some(json!({
            "currentPassword": initial_password,
            "newPassword": "updated-super-strong-pass"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (disk_cfg, _) = CatalogConfig::load_or_init(&config_path).unwrap();
    assert_eq!(disk_cfg.admin.password, "updated-super-strong-pass");
    assert_eq!(disk_cfg.sync.item_ttl_secs, 600);
    assert_eq!(disk_cfg.sync.listing_recheck_ttl_secs, 3_600);
    assert!(disk_cfg.sync.enable_backfill);

    // Batch > 200 rejected with 400 Bad Request
    let too_many: Vec<String> = (1..=201).map(|i| i.to_string()).collect();
    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(json!({ "ids": too_many })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[test]
fn upgrades_legacy_revisions_and_locks_existing_admin_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.db");
    {
        let repo = ServerRepo::open(&path).unwrap();
        let mut override_item = sample_item(8001, "Legacy override", 2_000, None);
        override_item.description = Some("LegacyDayBreak".into());
        override_item.source = MetadataSource::AdminOverride;
        repo.upsert_item(&override_item, true, true).unwrap();
        let mut private = sample_item(
            8003,
            "Account only",
            100,
            Some("https://example.test/private"),
        );
        private.status = WorkshopItemStatus::PrivateOrUnavailable;
        repo.upsert_item(&private, false, true).unwrap();
    }

    // Reproduce an older cache with a version 1 search index.
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "DROP INDEX idx_revisions_wid;
         ALTER TABLE workshop_item_revisions RENAME TO revision_fixture;
         CREATE TABLE workshop_item_revisions (
             id INTEGER PRIMARY KEY AUTOINCREMENT, workshop_id INTEGER NOT NULL,
             status TEXT NOT NULL, title TEXT NOT NULL, time_updated INTEGER,
             dependencies_json TEXT NOT NULL, source TEXT NOT NULL,
             trust_score INTEGER NOT NULL, recorded_at TEXT NOT NULL
         );
         INSERT INTO workshop_item_revisions
             SELECT id, workshop_id, status, title, time_updated, dependencies_json,
                    source, 60, recorded_at
             FROM revision_fixture;
         DROP TABLE revision_fixture;
         CREATE INDEX idx_revisions_wid ON workshop_item_revisions(workshop_id, id DESC);
         DROP INDEX IF EXISTS idx_workshop_items_admin_override_v1;
         ALTER TABLE workshop_items DROP COLUMN is_admin_override;
         ALTER TABLE workshop_items DROP COLUMN steam_version;
         ALTER TABLE workshop_items DROP COLUMN previews_json;
         DROP TABLE workshop_items_fts;
         CREATE VIRTUAL TABLE workshop_items_fts USING fts5(
             title_tokens, title_compact, title_pinyin, creator_tokens, desc_tokens
         );
         INSERT INTO workshop_items_fts (rowid, title_tokens, desc_tokens)
         VALUES (8001, 'legacy override', 'legacy day break'), (8003, 'account only', '');
         UPDATE sync_state SET value = '1' WHERE key = 'search_index_version';",
    )
    .unwrap();
    drop(conn);

    let repo = ServerRepo::open(&path).unwrap();
    let outcome = |id| {
        WorkshopObservation::from(WorkshopFetchOutcome::Found {
            item: sample_item(id, "Steam update", 200, None),
        })
    };
    let summary = repo
        .apply_upstream_outcomes(&[outcome(8001), outcome(8002)])
        .unwrap();
    assert_eq!(summary.skipped_overrides, 1);
    assert_eq!(summary.active_upserted, 1);

    let stored = repo.get_item(WorkshopId(8001)).unwrap().unwrap();
    assert!(stored.is_admin_override);
    assert_eq!(stored.record.title, "Legacy override");
    let historical = repo.list_revisions(WorkshopId(8001)).unwrap();
    assert_eq!(historical.len(), 1);
    assert_eq!(historical[0].title, "Legacy override");
    let private = repo.get_item(WorkshopId(8003)).unwrap().unwrap().record;
    assert_eq!(private.status, WorkshopItemStatus::PrivateOrUnavailable);
    assert_eq!(private.title, "Workshop #8003");
    assert!(private.file_url.is_none());
    for (query, expected) in [("legacydaybreak", 1), ("account only", 0)] {
        let res = repo
            .search(
                &l4a_protocol::SearchQuery {
                    query: Some(query.into()),
                    ..Default::default()
                },
                false,
            )
            .unwrap();
        assert_eq!(res.total, expected, "{query}");
    }
    let written = repo.list_revisions(WorkshopId(8002)).unwrap();
    assert_eq!(written.len(), 1);
    assert!(written[0].id > historical[0].id);

    // Reopening a legacy DB without the FTS5 table automatically builds the search index.
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "DROP TABLE IF EXISTS workshop_items_fts;
         DELETE FROM sync_state WHERE key = 'search_index_version';",
    )
    .unwrap();
    drop(conn);

    let rebuilt_repo = ServerRepo::open(&path).unwrap();
    let res = rebuilt_repo
        .search(
            &l4a_protocol::SearchQuery {
                query: Some("LegacyOverride".into()),
                ..Default::default()
            },
            false,
        )
        .unwrap();
    assert_eq!(res.total, 1);
    assert_eq!(res.items[0].workshop_id, WorkshopId(8001));

    assert!(rebuilt_repo
        .clear_admin_override(WorkshopId(8001), "test")
        .unwrap());
    let summary = rebuilt_repo
        .apply_upstream_outcomes(&[outcome(8001)])
        .unwrap();
    assert_eq!(summary.active_upserted, 1);
    let item = rebuilt_repo
        .get_item(WorkshopId(8001))
        .unwrap()
        .unwrap()
        .record;
    assert_eq!(item.time_updated, Some(200));
    assert_eq!(item.title, "Steam update");
}

#[test]
fn upstream_refresh_reindexes_only_changed_effective_search_fields() {
    let repo = ServerRepo::open_in_memory().unwrap();
    let mut item = sample_item(8501, "Original map", 100, None);
    item.description = Some("DayBreak".into());
    repo.upsert_item(&item, false, true).unwrap();

    // Abort the refresh if it tries to touch an FTS content row.
    repo.with_transaction(|tx| {
        tx.execute_batch(
            "CREATE TEMP TRIGGER fail_search_delete BEFORE DELETE ON workshop_items_fts_content
              BEGIN SELECT RAISE(ABORT, 'unexpected search index delete'); END;
             CREATE TEMP TRIGGER fail_search_insert BEFORE INSERT ON workshop_items_fts_content
              BEGIN SELECT RAISE(ABORT, 'unexpected search index insert'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    let refresh = |item: &WorkshopItemRecord| {
        let observation = WorkshopFetchOutcome::Found { item: item.clone() }.into();
        let summary = repo.apply_upstream_outcomes(&[observation]).unwrap();
        assert_eq!(summary.active_upserted, 1);
    };
    item.fetched_at += chrono::TimeDelta::seconds(1);
    refresh(&item);
    item.creator_name = None;
    item.description = None;
    item.fetched_at += chrono::TimeDelta::seconds(1);
    refresh(&item);
    let stored = repo.get_item(item.workshop_id).unwrap().unwrap();
    assert_eq!(stored.last_verified_at, item.fetched_at);
    assert_eq!(stored.record.creator_name.as_deref(), Some("Mapper"));
    assert_eq!(stored.record.description.as_deref(), Some("DayBreak"));

    repo.with_transaction(|tx| {
        tx.execute_batch("DROP TRIGGER fail_search_delete; DROP TRIGGER fail_search_insert;")?;
        Ok(())
    })
    .unwrap();
    let total = |query: &str| {
        repo.search(
            &l4a_protocol::SearchQuery {
                query: Some(query.into()),
                ..Default::default()
            },
            false,
        )
        .unwrap()
        .total
    };
    item.creator_name = Some("OtherAuthor".into());
    item.fetched_at += chrono::TimeDelta::seconds(1);
    refresh(&item);
    assert_eq!(total("otherauthor"), 1);
    assert_eq!(total("mapper"), 0);
    assert_eq!(total("daybreak"), 1);

    item.creator_name = None;
    item.description = Some("EarlyDays".into());
    item.fetched_at += chrono::TimeDelta::seconds(1);
    refresh(&item);
    assert_eq!(total("earlydays"), 1);
    assert_eq!(total("daybreak"), 0);
    assert_eq!(total("otherauthor"), 1);

    item.title = "Renamed map".into();
    item.fetched_at += chrono::TimeDelta::seconds(1);
    refresh(&item);
    assert_eq!(total("renamed"), 1);
    assert_eq!(total("original"), 0);
}

#[tokio::test]
async fn incremental_checkpoint_resumes_after_restart_and_ignores_read_through() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let mut config = CatalogConfig::default();
    config.sync.incremental_pages_per_tick = 1;
    let store = Arc::new(CatalogConfigStore::new(None, config));
    let open = || {
        ServerState::with_components(
            store.clone(),
            Arc::new(ServerRepo::open(&path).unwrap()),
            upstream.clone(),
        )
    };
    let page = |id, updated, next: Option<&str>| WorkshopQueryPage {
        total: 4,
        next_cursor: next.map(str::to_owned),
        outcomes: vec![WorkshopFetchOutcome::Found {
            item: sample_item(id, "Incremental item", updated, None),
        }
        .into()],
    };
    let install = |cursor, page| {
        upstream.insert_query_page(
            QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
            MATCHING_FILE_TYPE_ITEMS,
            cursor,
            page,
        );
    };

    let state = open();
    install("*", page(8101, 100, None));
    state.sync.run_incremental_once().await.unwrap();
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(100)
    );

    upstream.insert_item(sample_item(8102, "Read through", 999, None));
    state
        .sync
        .resolve_single_item(WorkshopId(8102), false)
        .await
        .unwrap();
    install("*", page(8103, 300, Some("next")));
    install("next", page(8104, 200, Some("boundary")));
    install("boundary", page(8105, 50, Some("older")));

    state.sync.run_incremental_once().await.unwrap();
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(100)
    );
    drop(state);

    let state = open();
    state.sync.run_incremental_once().await.unwrap();
    assert!(state.repo.get_item(WorkshopId(8104)).unwrap().is_some());
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(100)
    );
    state.sync.run_incremental_once().await.unwrap();
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(300)
    );
}

#[tokio::test]
async fn incremental_initial_scan_resumes_v2_history_and_continues_past_an_empty_head() {
    for upgrading_v2 in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("catalog.db");
        let upstream = Arc::new(MockWorkshopUpstream::new());
        let mut config = CatalogConfig::default();
        config.sync.incremental_pages_per_tick = 1;
        let store = Arc::new(CatalogConfigStore::new(None, config));
        let open = || {
            ServerState::with_components(
                store.clone(),
                Arc::new(ServerRepo::open(&path).unwrap()),
                upstream.clone(),
            )
        };

        for (cursor, observations, next) in [
            ("*", Vec::new(), Some("first")),
            (
                "first",
                vec![WorkshopFetchOutcome::Found {
                    item: sample_item(8110, "Workshop map", 200, None),
                }
                .into()],
                Some("last"),
            ),
            (
                "last",
                vec![WorkshopFetchOutcome::Found {
                    item: sample_item(8111, "Older workshop map", 100, None),
                }
                .into()],
                None,
            ),
        ] {
            upstream.insert_query_page(
                QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
                MATCHING_FILE_TYPE_ITEMS,
                cursor,
                WorkshopQueryPage {
                    total: 3,
                    next_cursor: next.map(str::to_owned),
                    outcomes: observations,
                },
            );
        }

        let state = open();
        if upgrading_v2 {
            state
                .repo
                .set_sync_state(
                    "incremental_scan",
                    r#"{"checkpoint":null,"pending":{"cursor":"first","newest":300}}"#,
                )
                .unwrap();
        }
        state.sync.run_incremental_once().await.unwrap();
        assert_eq!(
            state.sync.status().await.unwrap().high_water_time_updated,
            None
        );
        drop(state);

        let state = open();
        assert_eq!(state.sync.run_incremental_once().await.unwrap(), 1);
        let status = state.sync.status().await.unwrap();
        let id = if upgrading_v2 { 8111 } else { 8110 };
        assert!(state.repo.get_item(WorkshopId(id)).unwrap().is_some());
        assert_eq!(
            status.high_water_time_updated,
            Some(if upgrading_v2 { 300 } else { 200 })
        );
    }
}

#[tokio::test]
async fn config_write_failure_preserves_password_settings_and_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.toml");
    std::fs::create_dir(&path).unwrap();
    let mut config = CatalogConfig::default();
    config.admin.password = "old-password".into();
    let store = Arc::new(CatalogConfigStore::new(Some(path.clone()), config));
    let state = ServerState::with_components(
        store.clone(),
        Arc::new(ServerRepo::open_in_memory().unwrap()),
        Arc::new(MockWorkshopUpstream::new()),
    );
    let app = build_router(state.clone());

    let old_interval = store.get().sync.incremental_interval_secs;
    assert!(store
        .update(|cfg| cfg.sync.incremental_interval_secs = 321)
        .is_err());
    assert_eq!(store.get().sync.incremental_interval_secs, old_interval);
    let other_session = state.auth.login("admin", "old-password").unwrap();
    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/admin/auth/password",
        vec![("X-Admin-Token", "old-password")],
        Some(json!({"currentPassword": "old-password", "newPassword": "new-password"})),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(store.get().admin.password, "old-password");
    assert!(state.auth.login("admin", "old-password").is_ok());
    assert!(state.auth.login("admin", "new-password").is_err());
    let (status, _) = json_request(
        &app,
        "GET",
        "/api/v1/admin/stats",
        vec![("X-Admin-Token", &other_session.token)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn restricted_details_stay_out_of_public_item_and_search_responses() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state = ServerState::in_memory_with_upstream("admin-password", upstream.clone()).unwrap();
    let app = build_router(state.clone());
    let public = sample_item(8201, "Public title", 100, None);
    state.repo.upsert_item(&public, false, true).unwrap();

    let mut private = sample_item(
        8201,
        "Account only",
        200,
        Some("https://example.test/private"),
    );
    private.status = WorkshopItemStatus::PrivateOrUnavailable;
    upstream.insert_item(private);
    let (status, bytes) =
        json_request(&app, "GET", "/api/v1/items/8201?refresh=true", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let item: WorkshopItemRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(item.status, WorkshopItemStatus::PrivateOrUnavailable);
    assert_eq!(item.source, MetadataSource::CatalogServer);
    assert_eq!(item.title, "Workshop #8201");
    assert!(item.file_url.is_none());
    assert!(item.preview_url.is_none());

    let (status, bytes) =
        json_request(&app, "GET", "/api/v1/items/search?q=8201", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let results: SearchResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(results.items.len(), 1);
    assert_eq!(results.items[0].source, MetadataSource::CatalogServer);
    assert_eq!(results.items[0].title, "Workshop #8201");

    // Scrubbed private metadata must not linger in the FTS5 search index either.
    for leaked in ["Public", "Account"] {
        let (status, bytes) = json_request(
            &app,
            "GET",
            &format!("/api/v1/items/search?q={leaked}"),
            vec![],
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let results: SearchResponse = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            results.total, 0,
            "scrubbed term {leaked} leaked into search"
        );
    }
}

#[tokio::test]
async fn private_tombstones_are_scrubbed_on_upgrade_and_unlock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    {
        let repo = ServerRepo::open(&path).unwrap();
        repo.with_transaction(|tx| {
            tx.execute_batch(
                "UPDATE sync_state SET value = '2' WHERE key = 'data_migration_version';
                 INSERT INTO workshop_items (
                     workshop_id, file_type, status, title, source, fetched_at, last_verified_at,
                     creator_steam_id, file_size, time_created, time_updated, subscriptions, favorites
                 ) VALUES (
                     8221, 'item', 'private_or_unavailable', 'Workshop #8221', 'steam_kit',
                     '2024-01-01T00:00:00Z', '2024-01-01T00:00:00Z', '123', 77, 100, 200, 3, 4
                 );",
            )?;
            Ok(())
        })
        .unwrap();
    }

    let repo = Arc::new(ServerRepo::open(&path).unwrap());
    let mut locked = sample_item(
        8222,
        "Hidden override",
        300,
        Some("https://example.test/item"),
    );
    locked.status = WorkshopItemStatus::PrivateOrUnavailable;
    locked.source = MetadataSource::AdminOverride;
    locked.dependencies.push(WorkshopDependency {
        workshop_id: WorkshopId(8223),
        title: Some("Hidden dependency".into()),
        required: true,
    });
    repo.upsert_item(&locked, true, true).unwrap();

    let upstream = Arc::new(MockWorkshopUpstream::new());
    upstream.set_fail_fetches(true);
    let mut cfg = CatalogConfig::default();
    cfg.admin.password = "admin-password".into();
    let app = build_router(ServerState::with_components(
        Arc::new(CatalogConfigStore::new(None, cfg)),
        repo.clone(),
        upstream,
    ));
    let (status, _) = json_request(
        &app,
        "DELETE",
        "/api/v1/admin/items/8222/override",
        vec![("X-Admin-Token", "admin-password")],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    for id in [8221, 8222] {
        let (status, bytes) =
            json_request(&app, "GET", &format!("/api/v1/items/{id}"), vec![], None).await;
        assert_eq!(status, StatusCode::OK);
        let item: WorkshopItemRecord = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(item.status, WorkshopItemStatus::PrivateOrUnavailable);
        assert_eq!(item.title, format!("Workshop #{id}"));
        assert!(item.description.is_none() && item.creator_name.is_none());
        assert!(item.creator_steam_id.is_none() && item.file_size.is_none());
        assert!(item.time_created.is_none() && item.time_updated.is_none());
        assert!(item.subscriptions.is_none() && item.favorites.is_none());
        assert!(item.preview_url.is_none() && item.file_url.is_none());
        assert!(item.previews.is_empty() && item.tags.is_empty() && item.dependencies.is_empty());
    }
    let search = repo
        .search(
            &SearchQuery {
                query: Some("Hidden override".into()),
                ..Default::default()
            },
            false,
        )
        .unwrap();
    assert_eq!(search.total, 0);

    let reopened = ServerRepo::open(&path).unwrap();
    let unlocked = reopened.get_item(WorkshopId(8222)).unwrap().unwrap();
    assert!(!unlocked.is_admin_override);
    assert_eq!(unlocked.record.title, "Workshop #8222");
    assert!(unlocked.record.file_url.is_none());
}

#[tokio::test]
async fn cancelling_refresh_request_does_not_strand_singleflight() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
    let store = Arc::new(CatalogConfigStore::new(None, CatalogConfig::default()));
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let wid = WorkshopId(8301);
    upstream.insert_item(sample_item(wid.as_u64(), "Refresh item", 100, None));
    let state = ServerState::with_components(store, repo.clone(), upstream.clone());

    // Hold the writer so the refresh is in flight when its originating request is aborted.
    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let hold_writer = tokio::task::spawn_blocking(move || {
        repo.with_transaction(|_| {
            locked_tx.send(()).unwrap();
            let _ = release_rx.blocking_recv();
            Ok(())
        })
    });
    locked_rx.await.unwrap();
    let sync = state.sync.clone();
    let leader = tokio::spawn(async move { sync.resolve_single_item(wid, false).await });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while upstream.fetch_count(wid) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    leader.abort();
    assert!(leader.await.unwrap_err().is_cancelled());
    release_tx.send(()).unwrap();
    hold_writer.await.unwrap().unwrap();

    let result = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        state.sync.resolve_single_item(wid, true),
    )
    .await
    .unwrap()
    .unwrap()
    .unwrap();
    assert_eq!(result.workshop_id, wid);
}

#[test]
fn rejects_old_steam_versions_and_observations_after_a_tombstone() {
    let repo = ServerRepo::open(std::path::Path::new(":memory:")).unwrap();
    let now = Utc::now();
    let wid = WorkshopId(8401);
    let found = |wid: WorkshopId, ver, offset| {
        let mut item = sample_item(
            wid.as_u64(),
            "Public map",
            ver,
            Some(if ver == 200 {
                "https://example.test/v2.vpk"
            } else {
                "https://example.test/v1.vpk"
            }),
        );
        item.fetched_at = now + chrono::Duration::seconds(offset);
        WorkshopObservation::from(WorkshopFetchOutcome::Found { item })
    };
    let private = |wid, offset| {
        WorkshopObservation::from(WorkshopFetchOutcome::PrivateOrUnavailable {
            workshop_id: wid,
            source: MetadataSource::SteamKit,
            observed_at: now + chrono::Duration::seconds(offset),
            reason: None,
        })
    };

    let initial = found(wid, 200, 0);
    repo.apply_upstream_outcomes(&[initial]).unwrap();
    let summary = repo
        .apply_upstream_outcomes(&[found(wid, 100, 1), private(wid, -1)])
        .unwrap();
    assert_eq!(summary.skipped_stale, 2);
    let current = repo.get_item(wid).unwrap().unwrap();
    assert_eq!(current.last_verified_at, now);
    assert_eq!(
        current.record.file_url.as_deref(),
        Some("https://example.test/v2.vpk")
    );
    assert_eq!(current.record.time_updated, Some(200));

    repo.apply_upstream_outcomes(&[private(wid, 2)]).unwrap();
    let summary = repo
        .apply_upstream_outcomes(&[found(wid, 200, 1), found(wid, 100, 3)])
        .unwrap();
    assert_eq!(summary.skipped_stale, 2);
    let current = repo.get_item(wid).unwrap().unwrap().record;
    assert_eq!(current.status, WorkshopItemStatus::PrivateOrUnavailable);
    assert!(current.file_url.is_none());

    let unknown = WorkshopId(8402);
    repo.apply_upstream_outcomes(&[private(unknown, 2)])
        .unwrap();
    repo.apply_upstream_outcomes(&[found(unknown, 200, 1)])
        .unwrap();
    assert!(repo.get_item(unknown).unwrap().is_none());

    repo.apply_upstream_outcomes(&[found(wid, 200, 4)]).unwrap();
    assert_eq!(
        repo.get_item(wid).unwrap().unwrap().record.status,
        WorkshopItemStatus::Active
    );
}

#[test]
fn empty_steam_gallery_replaces_cached_previews_and_dependency_order_is_ignored() {
    let repo = ServerRepo::open_in_memory().unwrap();
    let mut item = sample_item(8451, "Map", 200, None);
    item.dependencies = [8481, 8471]
        .into_iter()
        .map(|id| WorkshopDependency {
            workshop_id: WorkshopId(id),
            title: None,
            required: true,
        })
        .collect();
    let wid = item.workshop_id;
    let observation = |item| WorkshopObservation::from(WorkshopFetchOutcome::Found { item });
    repo.apply_upstream_outcomes(&[observation(item.clone())])
        .unwrap();
    assert_eq!(
        repo.get_item(wid).unwrap().unwrap().record.previews.len(),
        1
    );

    item.fetched_at += chrono::Duration::milliseconds(1);
    repo.apply_upstream_outcomes(&[observation(item.clone())])
        .unwrap();
    assert_eq!(repo.list_revisions(wid).unwrap().len(), 1);

    item.fetched_at += chrono::Duration::milliseconds(1);
    item.time_updated = Some(300);
    item.previews.clear();
    repo.apply_upstream_outcomes(&[observation(item)]).unwrap();
    assert!(repo
        .get_item(wid)
        .unwrap()
        .unwrap()
        .record
        .previews
        .is_empty());
    assert_eq!(repo.list_revisions(wid).unwrap().len(), 2);
}

#[tokio::test]
async fn public_search_keeps_indexed_items_past_ttl_and_excludes_read_through_and_unlisted() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let app = build_router(state.clone());

    // 1. An indexed catalog item older than item_ttl_secs stays visible in public homepage & search.
    let older_indexed = WorkshopItemRecord {
        fetched_at: Utc::now() - chrono::Duration::hours(2),
        subscriptions: Some(250_000),
        ..sample_item(
            8501,
            "Map indexed earlier",
            100,
            Some("https://example.test/old.vpk"),
        )
    };
    state.repo.upsert_item(&older_indexed, false, true).unwrap();
    let mut newer_indexed = sample_item(8502, "Map indexed recently", 200, None);
    newer_indexed.subscriptions = Some(10_000);
    state.repo.upsert_item(&newer_indexed, false, true).unwrap();

    // 2. A client read-through pull (e.g. syncing a user's installed addons) caches items for ID lookup,
    //    but MUST NOT place them onto the public Workshop homepage or search results.
    let mut installed_addon_a = sample_item(
        8504,
        "Map personal installed A",
        350,
        Some("https://example.test/installed_a.vpk"),
    );
    installed_addon_a.subscriptions = Some(9_000_000);
    let mut installed_addon_b = sample_item(
        8505,
        "Map personal installed B",
        360,
        Some("https://example.test/installed_b.vpk"),
    );
    installed_addon_b.subscriptions = Some(8_000_000);
    upstream.insert_item(installed_addon_a.clone());
    upstream.insert_item(installed_addon_b);
    upstream.insert_outcome(
        WorkshopId(8503),
        WorkshopObservation {
            outcome: WorkshopFetchOutcome::Found {
                item: sample_item(
                    8503,
                    "Map unlisted",
                    300,
                    Some("https://example.test/unlisted.vpk"),
                ),
            },
            listed: false,
            consumer_appid: None,
        },
    );

    // Client pulls installed addons via batch read-through and unlisted item via direct GET.
    let (status, batch_bytes) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(json!({ "ids": ["8504", "8505"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let batch: BatchItemsResponse = serde_json::from_slice(&batch_bytes).unwrap();
    assert_eq!(batch.items.len(), 2);
    assert_eq!(upstream.fetch_count(WorkshopId(8504)), 1);

    // Subsequent direct lookup hits SQLite cache without hitting upstream again.
    let (status, _) = json_request(&app, "GET", "/api/v1/items/8504", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(upstream.fetch_count(WorkshopId(8504)), 1);

    // Direct lookup of unlisted item still works.
    let (status, data) =
        json_request(&app, "GET", "/api/v1/items/8503?refresh=true", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let unlisted_item: WorkshopItemRecord = serde_json::from_slice(&data).unwrap();
    assert!(unlisted_item.file_url.is_some());

    // Public Workshop homepage (no query) shows ONLY catalog-indexed items (including >TTL item 8501),
    // and NONE of the read-through-only installed addons or unlisted items.
    assert_eq!(search_result_ids(&app, "").await, (2, vec![8501, 8502]));
    assert_eq!(
        search_result_ids(&app, "q=map").await,
        (2, vec![8501, 8502])
    );
    assert_eq!(search_result_ids(&app, "q=personal").await, (0, vec![]));

    // Refreshing an already-indexed item via read-through does not displace other older indexed items.
    upstream.insert_item(newer_indexed.clone());
    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(json!({ "ids": ["8502"], "forceRefresh": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(search_result_ids(&app, "").await, (2, vec![8501, 8502]));

    // Admin search still sees all cached rows (indexed + read-through + unlisted).
    let (status, data) = json_request(
        &app,
        "GET",
        "/api/v1/admin/items/search?q=map",
        vec![("X-Admin-Token", "test-admin-password")],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items: SearchResponse = serde_json::from_slice(&data).unwrap();
    assert_eq!(items.total, 5);

    // Admin single-item refresh preserves cache-only status and does NOT leak read-through item onto homepage.
    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/admin/items/8505/refresh",
        vec![("X-Admin-Token", "test-admin-password")],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(search_result_ids(&app, "").await, (2, vec![8501, 8502]));

    // The public feed can promote an entry even when the ID lookup has a newer snapshot.
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: WorkshopItemRecord {
                    fetched_at: installed_addon_a.fetched_at - chrono::Duration::seconds(1),
                    ..installed_addon_a
                },
            }
            .into()],
        },
    );
    assert_eq!(state.sync.run_incremental_once().await.unwrap(), 1);
    assert_eq!(
        search_result_ids(&app, "").await,
        (3, vec![8504, 8501, 8502])
    );

    // Admin overrides publish a listed cache entry while preserving an unlisted entry's visibility.
    for id in [8505, 8503] {
        let (status, _) = json_request(
            &app,
            "POST",
            &format!("/api/v1/admin/items/{id}/override"),
            vec![("X-Admin-Token", "test-admin-password")],
            Some(json!({ "status": "active", "title": "Curated map" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    assert_eq!(search_result_ids(&app, "q=curated").await, (1, vec![8505]));
}

#[tokio::test]
async fn listing_recheck_hides_restricted_metadata_without_incremental_sync() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| {
            cfg.sync.enable_incremental_sync = false;
            cfg.sync.enable_read_through = false;
            cfg.sync.listing_recheck_ttl_secs = 3_600;
        })
        .unwrap();
    let app = build_router(state.clone());

    let private_id = WorkshopId(8601);
    let unlisted_id = WorkshopId(8602);
    for (id, title) in [
        (private_id, "Formerly public"),
        (unlisted_id, "Unlisted map"),
    ] {
        let mut item = sample_item(
            id.as_u64(),
            title,
            100,
            Some("https://example.test/map.vpk"),
        );
        item.fetched_at -= chrono::Duration::hours(2);
        state.repo.upsert_item(&item, false, true).unwrap();
    }
    assert_eq!(search_result_ids(&app, "").await, (2, vec![8601, 8602]));
    upstream.insert_outcome(
        private_id,
        WorkshopFetchOutcome::PrivateOrUnavailable {
            workshop_id: private_id,
            source: MetadataSource::SteamKit,
            observed_at: Utc::now(),
            reason: None,
        },
    );
    upstream.insert_outcome(
        unlisted_id,
        WorkshopObservation {
            outcome: WorkshopFetchOutcome::Found {
                item: sample_item(
                    8602,
                    "Unlisted map",
                    100,
                    Some("https://example.test/map.vpk"),
                ),
            },
            listed: false,
            consumer_appid: None,
        },
    );
    let _workers = state.sync.spawn_background_workers().drop_guard();
    let tombstone = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let item = state.repo.get_item(private_id).unwrap().unwrap().record;
            if item.status == WorkshopItemStatus::PrivateOrUnavailable {
                break item;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(tombstone.title, "Workshop #8601");
    assert!(tombstone.file_url.is_none());
    assert!(tombstone.preview_url.is_none());
    assert!(tombstone.previews.is_empty());
    assert_eq!(search_result_ids(&app, "").await, (1, vec![8601]));
    assert_eq!(search_result_ids(&app, "q=formerly").await, (0, vec![]));
    assert_eq!(search_result_ids(&app, "q=8602").await, (0, vec![]));
    assert!(state
        .sync
        .status()
        .await
        .unwrap()
        .last_incremental_at
        .is_none());
}

#[tokio::test]
async fn migration_keeps_legacy_rows_cache_only_until_rediscovered_by_a_feed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.db");
    let backfilled = sample_item(9101, "Backfilled item", 100, None);
    let mut read_through = sample_item(9102, "Personal cached item", 100, None);
    read_through.fetched_at -= chrono::Duration::hours(2);
    {
        let repo = ServerRepo::open(&path).unwrap();
        repo.upsert_item(&backfilled, false, true).unwrap();
        repo.upsert_item(&read_through, false, true).unwrap();
        let mut admin_override = sample_item(9103, "Admin override", 100, None);
        admin_override.source = MetadataSource::AdminOverride;
        repo.upsert_item(&admin_override, true, true).unwrap();
        repo.set_sync_state("incremental_scan", r#"{"checkpoint":100}"#)
            .unwrap();
        repo.set_sync_state("backfill_cursor", "DONE").unwrap();
        repo.set_sync_state("backfill_synced_total", "1").unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "DROP INDEX IF EXISTS idx_workshop_items_catalog_public;
             DROP INDEX IF EXISTS idx_workshop_items_catalog_public_v2;
             DROP INDEX IF EXISTS idx_workshop_items_catalog_relevance_v1;
             DROP INDEX IF EXISTS idx_workshop_items_listed_updated_v2;
             DROP INDEX IF EXISTS idx_workshop_items_listed_newest_v2;
             DROP INDEX IF EXISTS idx_workshop_items_counts_v1;
             ALTER TABLE workshop_items DROP COLUMN catalog_indexed;",
        )
        .unwrap();
    }

    let upstream = Arc::new(MockWorkshopUpstream::new());
    let repo = Arc::new(ServerRepo::open(&path).unwrap());
    let store = Arc::new(CatalogConfigStore::new(None, CatalogConfig::default()));
    let state = ServerState::with_components(store, repo.clone(), upstream.clone());
    let app = build_router(state.clone());
    assert_eq!(search_result_ids(&app, "").await, (1, vec![9103]));
    assert_eq!(
        repo.get_item(WorkshopId(9102)).unwrap().unwrap().record,
        read_through
    );
    let sync = state.sync.status().await.unwrap();
    assert!(sync.high_water_time_updated.is_none());
    assert!(sync.backfill_cursor.is_none());
    assert_eq!(sync.backfill_synced_total, 0);

    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopFetchOutcome::Found { item: backfilled }.into()],
        },
    );
    assert_eq!(state.sync.run_backfill_step_once().await.unwrap(), 1);
    assert_eq!(search_result_ids(&app, "").await, (2, vec![9101, 9103]));
    assert_eq!(search_result_ids(&app, "q=personal").await, (0, vec![]));

    let reopened = ServerRepo::open(&path).unwrap();
    assert_eq!(
        reopened
            .get_sync_state("backfill_cursor")
            .unwrap()
            .as_deref(),
        Some("DONE")
    );
    assert_eq!(reopened.search(&Default::default(), true).unwrap().total, 2);
}

#[tokio::test]
async fn backfill_counts_membership_only_promotions_with_its_cursor() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let app = build_router(state.clone());
    let repo = &state.repo;

    for id in [9301, 9302, 9303] {
        upstream.insert_outcome(
            WorkshopId(id),
            WorkshopObservation {
                outcome: WorkshopFetchOutcome::Found {
                    item: sample_item(
                        id,
                        "New cache metadata",
                        200,
                        Some("https://example.test/new.vpk"),
                    ),
                },
                listed: id != 9303,
                consumer_appid: None,
            },
        );
    }
    let ids = [WorkshopId(9301), WorkshopId(9302), WorkshopId(9303)];
    state.sync.resolve_batch(&ids, false).await.unwrap();
    assert_eq!(search_result_ids(&app, "").await, (0, vec![]));

    let feed_item = |id: WorkshopId, version, offset| {
        let last_verified = repo.get_item(id).unwrap().unwrap().last_verified_at;
        WorkshopFetchOutcome::Found {
            item: WorkshopItemRecord {
                fetched_at: last_verified + chrono::Duration::seconds(offset),
                ..sample_item(id.as_u64(), "Old feed metadata", version, None)
            },
        }
        .into()
    };
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 3,
            next_cursor: Some("next".into()),
            outcomes: vec![
                feed_item(ids[0], 200, -1),
                feed_item(ids[1], 100, 1),
                feed_item(ids[2], 200, -1),
            ],
        },
    );

    // Fail checkpointing after the page has been applied, then retry the same stale snapshots.
    repo.with_transaction(|tx| {
        tx.execute_batch(
            "CREATE TRIGGER fail_backfill_checkpoint BEFORE INSERT ON sync_state
             WHEN NEW.key = 'backfill_cursor'
             BEGIN SELECT RAISE(ABORT, 'checkpoint write failed'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    assert!(state.sync.run_backfill_step_once().await.is_err());
    assert_eq!(search_result_ids(&app, "").await, (0, vec![]));
    let sync = state.sync.status().await.unwrap();
    assert!(sync.backfill_cursor.is_none());
    assert_eq!(sync.backfill_synced_total, 0);

    repo.with_transaction(|tx| {
        tx.execute_batch("DROP TRIGGER fail_backfill_checkpoint")?;
        Ok(())
    })
    .unwrap();
    assert_eq!(state.sync.run_backfill_step_once().await.unwrap(), 2);
    let sync = state.sync.status().await.unwrap();
    assert_eq!(sync.backfill_cursor.as_deref(), Some("next"));
    assert_eq!(sync.backfill_synced_total, 2);
    assert_eq!(
        search_result_ids(&app, "q=new+cache").await,
        (2, vec![9301, 9302])
    );
    for id in &ids[..2] {
        let item = repo.get_item(*id).unwrap().unwrap().record;
        assert_eq!(item.title, "New cache metadata");
        assert_eq!(item.time_updated, Some(200));
        assert_eq!(
            item.file_url.as_deref(),
            Some("https://example.test/new.vpk")
        );
    }
}

#[tokio::test]
async fn private_dependency_titles_are_removed_from_public_parents() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let app = build_router(state.clone());
    state
        .repo
        .upsert_item(
            &sample_item(8601, "Dependency title", 100, None),
            false,
            true,
        )
        .unwrap();
    let mut parent = sample_item(8602, "Parent", 200, None);
    parent.dependencies = vec![WorkshopDependency {
        workshop_id: WorkshopId(8601),
        title: None,
        required: true,
    }];
    state.repo.upsert_item(&parent, false, true).unwrap();
    assert_eq!(
        state
            .repo
            .get_item(WorkshopId(8602))
            .unwrap()
            .unwrap()
            .record
            .dependencies[0]
            .title
            .as_deref(),
        Some("Dependency title")
    );

    upstream.insert_outcome(
        WorkshopId(8601),
        WorkshopFetchOutcome::PrivateOrUnavailable {
            workshop_id: WorkshopId(8601),
            source: MetadataSource::SteamKit,
            observed_at: Utc::now(),
            reason: None,
        },
    );
    state
        .sync
        .resolve_single_item(WorkshopId(8601), true)
        .await
        .unwrap();
    let title: Option<String> = state.repo.with_transaction(|tx| Ok(tx.query_row(
        "SELECT dep_title FROM workshop_item_dependencies WHERE parent_workshop_id = 8602 AND dep_workshop_id = 8601",
        [], |row| row.get(0),
    )?)).unwrap();
    assert!(title.is_none());

    upstream.insert_item(parent);
    let (status, data) =
        json_request(&app, "GET", "/api/v1/items/8602?refresh=true", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let item: WorkshopItemRecord = serde_json::from_slice(&data).unwrap();
    assert_eq!(item.dependencies[0].workshop_id, WorkshopId(8601));
    assert!(item.dependencies[0].title.is_none());
}

#[tokio::test]
async fn dependency_rename_refreshes_parent_with_unchanged_metadata() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state = ServerState::in_memory_with_upstream("admin-password", upstream.clone()).unwrap();
    let mut dep = sample_item(8611, "Original dependency title", 100, None);
    state.repo.upsert_item(&dep, false, true).unwrap();
    let mut parent = sample_item(8612, "Parent", 200, None);
    parent.dependencies.push(WorkshopDependency {
        workshop_id: dep.workshop_id,
        title: None,
        required: true,
    });
    state.repo.upsert_item(&parent, false, true).unwrap();
    let parent_id = parent.workshop_id;
    upstream.insert_item(parent);

    dep.title = "Renamed dependency".into();
    dep.time_updated = Some(101);
    upstream.insert_item(dep.clone());
    state
        .sync
        .resolve_single_item(dep.workshop_id, true)
        .await
        .unwrap();

    let refreshed = state
        .sync
        .resolve_single_item(parent_id, true)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        refreshed.dependencies[0].title.as_deref(),
        Some(dep.title.as_str())
    );
    assert_eq!(state.repo.list_revisions(parent_id).unwrap().len(), 1);
}

#[tokio::test]
async fn batch_keeps_successful_chunks_and_falls_back_only_for_failed_ids() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let app = build_router(state.clone());
    for id in 1..=100 {
        upstream.insert_item(sample_item(id, "Fetched map", 200, None));
    }
    state
        .repo
        .upsert_item(
            &sample_item(
                101,
                "Cached map",
                100,
                Some("https://example.test/cached.vpk"),
            ),
            false,
            true,
        )
        .unwrap();
    upstream.fail_details_containing(WorkshopId(102));
    let ids: Vec<_> = (1..=102).map(|id| id.to_string()).collect();
    let (status, data) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(json!({ "ids": ids, "forceRefresh": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let batch: BatchItemsResponse = serde_json::from_slice(&data).unwrap();
    assert_eq!(batch.items.len(), 101);
    assert_eq!(
        batch.items[100].file_url.as_deref(),
        Some("https://example.test/cached.vpk")
    );
    assert_eq!(batch.missing_ids, vec![WorkshopId(102)]);
}

#[tokio::test]
async fn batch_keeps_valid_matches_alongside_ids_outside_sqlite_range() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    upstream.insert_item(sample_item(42, "Valid uncached map", 100, None));
    upstream.insert_item(sample_item(u64::MAX - 1, "Unstorable map", 100, None));
    let app = build_router(state);

    let (status, data) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(
            json!({ "ids": [u64::MAX.to_string(), "42".to_string(), (u64::MAX - 1).to_string()] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let batch: BatchItemsResponse = serde_json::from_slice(&data).unwrap();
    assert_eq!(batch.items.len(), 2);
    assert_eq!(batch.items[0].workshop_id, WorkshopId(42));
    assert_eq!(batch.items[0].title, "Valid uncached map");
    assert_eq!(batch.items[1].workshop_id, WorkshopId(u64::MAX));
    assert_eq!(batch.items[1].status, WorkshopItemStatus::Removed);
    assert_eq!(batch.missing_ids, vec![WorkshopId(u64::MAX - 1)]);
}

async fn search_with_mode(
    app: &axum::Router,
    uri: &str,
    headers: Vec<(&str, &str)>,
) -> (StatusCode, Option<String>, SearchResponse) {
    let (status, resp_headers, bytes) = raw_request(app, "GET", uri, headers, None).await;
    let mode = resp_headers
        .get("x-l4a-search-mode")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let body: SearchResponse = serde_json::from_slice(&bytes).unwrap();
    (status, mode, body)
}

fn steam_req(
    query_type: u32,
    file_type: u32,
    page: u32,
    num_per_page: u32,
    search_text: Option<&str>,
    tag: Option<&str>,
    language: i32,
) -> SteamSearchRequest {
    SteamSearchRequest {
        query_type,
        file_type,
        page,
        num_per_page,
        search_text: search_text.map(str::to_string),
        required_tags: tag.map(|t| vec![t.to_string()]).unwrap_or_default(),
        language,
        days: (query_type == QUERY_TYPE_RANKED_BY_TREND).then_some(7),
        search_text_target: None,
    }
}

fn insert_steam_search_results(
    upstream: &MockWorkshopUpstream,
    request: SteamSearchRequest,
    outcomes: &[WorkshopObservation],
) {
    for size in [request.num_per_page, 100] {
        for (index, page) in outcomes.chunks(size as usize).enumerate() {
            upstream.insert_search_page(
                SteamSearchRequest {
                    page: index as u32 + 1,
                    num_per_page: size,
                    ..request.clone()
                },
                WorkshopQueryPage {
                    total: outcomes.len() as u64,
                    next_cursor: None,
                    outcomes: page.to_vec(),
                },
            );
        }
    }
}

#[tokio::test]
async fn hybrid_search_replicates_steam_relevance_promotes_local_pinyin_and_paginates_cleanly() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    // Local DB has description noise for "Early Days", a Chinese map for pinyin, and a camelCase map.
    let mut noise = sample_item(
        3832010631,
        "L4D2 - Custom Campaigns: Extended Subtitles",
        100,
        None,
    );
    noise.description = Some("Supported: Prague • Early Days • Hell Ride".into());
    noise.subscriptions = Some(84);
    state.repo.upsert_item(&noise, false, true).unwrap();

    let mut gz = sample_item(2396847377, "广州增城 （Zengcheng）Lv8.06", 200, None);
    gz.creator_name = Some("长远的梦".into());
    gz.subscriptions = Some(1_577_877);
    state.repo.upsert_item(&gz, false, true).unwrap();

    let mut day_break = sample_item(2750097524, "Day Break v2", 300, None);
    day_break.subscriptions = Some(36_450);
    state.repo.upsert_item(&day_break, false, true).unwrap();

    // The six Steam matches span two response pages of size 4.
    let early_part = |id: u64, title: &str, subs: u64| {
        let mut item = sample_item(
            id,
            title,
            500,
            Some(&format!("https://cdn.steamusercontent.com/ugc/{id}.vpk")),
        );
        item.subscriptions = Some(subs);
        WorkshopObservation::from(WorkshopFetchOutcome::Found { item })
    };
    insert_steam_search_results(
        &upstream,
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            4,
            Some("Early Days"),
            None,
            0,
        ),
        &[
            early_part(3560883926, "Early Days PART 1/6", 46_600),
            early_part(3561257025, "Early Days PART 6/6", 45_852),
            early_part(3560889923, "Early Days PART 5/6", 45_852),
            early_part(3560888138, "Early Days PART 4/6", 45_874),
            early_part(3560886975, "Early Days PART 3/6", 45_909),
            early_part(3560886114, "Early Days PART 2/6", 45_927),
        ],
    );

    // For pinyin "guangzhou", Steam only has weak description hits while local has 广州增城 (tier 4).
    let weak_steam = |id: u64, title: &str| {
        let mut item = sample_item(id, title, 400, None);
        item.description = Some("Map set near guangzhou".into());
        WorkshopObservation::from(WorkshopFetchOutcome::Found { item })
    };
    insert_steam_search_results(
        &upstream,
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            2,
            Some("guangzhou"),
            None,
            0,
        ),
        &[
            weak_steam(7001, "Weak Map A"),
            weak_steam(7002, "Weak Map B"),
            weak_steam(7003, "Weak Map C"),
        ],
    );

    let app = build_router(state);

    // 1. Steam Early Days ordering preserved; local description noise stays behind Steam pages.
    let (status, mode, p1) = search_with_mode(
        &app,
        "/api/v1/items/search?q=Early%20Days&page=1&pageSize=4",
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mode.as_deref(), Some("hybrid"));
    assert_eq!(p1.total, 7);
    assert_eq!(
        p1.items.iter().map(|i| i.workshop_id.0).collect::<Vec<_>>(),
        vec![3560883926, 3561257025, 3560889923, 3560888138]
    );

    let (status, mode, p2) = search_with_mode(
        &app,
        "/api/v1/items/search?q=Early%20Days&page=2&pageSize=4",
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mode.as_deref(), Some("hybrid"));
    assert_eq!(
        p2.items.iter().map(|i| i.workshop_id.0).collect::<Vec<_>>(),
        vec![3560886975, 3560886114, 3832010631]
    );

    // 2. Pinyin local strong hit promotes ahead of weak Steam hits, straddling pages cleanly.
    let (_, mode, gz_p1) = search_with_mode(
        &app,
        "/api/v1/items/search?q=guangzhou&page=1&pageSize=2",
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("hybrid"));
    assert_eq!(gz_p1.total, 4);
    assert_eq!(
        gz_p1
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![2396847377, 7001]
    );

    let (_, mode, gz_p2) = search_with_mode(
        &app,
        "/api/v1/items/search?q=guangzhou&page=2&pageSize=2",
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("hybrid"));
    assert_eq!(
        gz_p2
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![7002, 7003]
    );

    // 3. Spaceless compound query where Steam returns empty delegates to local matches.
    let (_, mode, db_res) = search_with_mode(&app, "/api/v1/items/search?q=DayBreak", vec![]).await;
    assert_eq!(mode.as_deref(), Some("hybrid"));
    assert_eq!(db_res.total, 1);
    assert_eq!(db_res.items[0].workshop_id, WorkshopId(2750097524));
}

#[tokio::test]
async fn hybrid_search_propagates_language_target_filetype_sorts_and_local_only_modes() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    let mut local_popular = sample_item(9501, "Local Top Map", 1000, None);
    local_popular.subscriptions = Some(100_000);
    local_popular.time_created = Some(500);
    state.repo.upsert_item(&local_popular, false, true).unwrap();

    let mut local_mid = sample_item(9502, "Alpha Local Map", 3000, None);
    local_mid.subscriptions = Some(20_000);
    local_mid.time_created = Some(3000);
    state.repo.upsert_item(&local_mid, false, true).unwrap();

    let mut local_removed = sample_item(9503, "Removed Local Map", 500, None);
    local_removed.status = WorkshopItemStatus::Removed;
    local_removed.time_created = Some(400);
    state.repo.upsert_item(&local_removed, false, true).unwrap();

    let mut steam_high = sample_item(9601, "Steam Popular Map", 2000, None);
    steam_high.subscriptions = Some(50_000);
    steam_high.time_created = Some(2000);
    let mut steam_low = sample_item(9602, "Steam Newer Map", 4000, None);
    steam_low.subscriptions = Some(10_000);
    steam_low.time_created = Some(4000);

    for sort_qt in [
        QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
    ] {
        upstream.insert_search_page(
            steam_req(sort_qt, MATCHING_FILE_TYPE_ITEMS, 1, 10, None, None, 0),
            WorkshopQueryPage {
                total: 2,
                next_cursor: None,
                outcomes: vec![
                    WorkshopObservation::from(WorkshopFetchOutcome::Found {
                        item: steam_high.clone(),
                    }),
                    WorkshopObservation::from(WorkshopFetchOutcome::Found {
                        item: steam_low.clone(),
                    }),
                ],
            },
        );
    }

    let app = build_router(state);

    // Language mapping: ?lang=zh-CN -> 6, ?lang=en -> 0, Accept-Language: zh-TW -> 7
    let _ = search_with_mode(
        &app,
        "/api/v1/items/search?q=Early%20Days&lang=zh-CN",
        vec![],
    )
    .await;
    let _ = search_with_mode(
        &app,
        "/api/v1/items/search?q=Early%20Days&lang=en",
        vec![("Accept-Language", "zh-CN,zh;q=0.9")],
    )
    .await;
    let _ = search_with_mode(
        &app,
        "/api/v1/items/search?q=Early%20Days",
        vec![
            ("Accept-Language", "en-US;q=0.4"),
            ("Accept-Language", "zh-TW;q=0.9"),
        ],
    )
    .await;
    let _ = search_with_mode(
        &app,
        "/api/v1/items/search?q=Early%20Days&searchTarget=title&fileType=collection&sort=trend",
        vec![],
    )
    .await;

    let recorded = upstream.recorded_searches();
    assert_eq!(recorded[0].language, 6);
    assert_eq!(recorded[1].language, 0);
    assert_eq!(recorded[2].language, 7);
    assert_eq!(recorded[3].query_type, QUERY_TYPE_RANKED_BY_TREND);
    assert_eq!(recorded[3].days, Some(7));
    assert_eq!(recorded[3].file_type, MATCHING_FILE_TYPE_COLLECTIONS);
    assert_eq!(
        recorded[3].search_text_target,
        Some(SteamSearchTarget::Title)
    );

    // Deterministic merge sorts across Steam + local items
    let (_, mode, subs) = search_with_mode(
        &app,
        "/api/v1/items/search?sort=subscriptions&pageSize=10",
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("hybrid"));
    assert_eq!(
        subs.items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9501, 9601, 9502, 9602, 9503]
    );

    let (_, _, upd) = search_with_mode(
        &app,
        "/api/v1/items/search?sort=updated&pageSize=10",
        vec![],
    )
    .await;
    assert_eq!(
        upd.items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9602, 9502, 9601, 9501, 9503]
    );

    let (_, _, newest) =
        search_with_mode(&app, "/api/v1/items/search?sort=newest&pageSize=10", vec![]).await;
    assert_eq!(
        newest
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9602, 9502, 9601, 9501, 9503]
    );

    // Local-only modes do not call upstream search_files
    let count_before = upstream.recorded_searches().len();
    for uri in [
        "/api/v1/items/search?sort=title",
        "/api/v1/items/search?sort=updated_asc",
        "/api/v1/items/search?status=removed",
    ] {
        let (status, mode, _) = search_with_mode(&app, uri, vec![]).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(mode.as_deref(), Some("local"), "{uri}");
    }
    let (status, bytes) = json_request(
        &app,
        "GET",
        "/api/v1/admin/items/search?q=Local",
        vec![("X-Admin-Token", "test-admin-password")],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let admin_res: SearchResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(admin_res.total, 3);
    assert_eq!(upstream.recorded_searches().len(), count_before);
}

#[tokio::test]
async fn hybrid_search_respects_admin_overrides_privacy_creator_enrichment_and_cache_warming() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let now = Utc::now();

    // 5101: Admin override
    let override_item = sample_item(5101, "Steam Title 5101", 100, None);
    state.repo.upsert_item(&override_item, false, true).unwrap();
    state
        .repo
        .apply_admin_override(
            WorkshopId(5101),
            "admin",
            l4a_protocol::AdminItemOverrideRequest {
                status: WorkshopItemStatus::Active,
                title: Some("Overridden Title 5101".into()),
                description: None,
                file_url: Some("https://mirror.example.com/5101.vpk".into()),
                preview_url: None,
                dependencies: None,
                reason: Some("Manual fix".into()),
            },
        )
        .unwrap();

    // 5102: Locally tombstoned PrivateOrUnavailable (fresher than Steam mock observation)
    let mut priv_seed = sample_item(5102, "Was Public 5102", 100, None);
    priv_seed.fetched_at = now;
    state.repo.upsert_item(&priv_seed, false, true).unwrap();
    state
        .repo
        .apply_upstream_outcomes(&[WorkshopObservation {
            outcome: WorkshopFetchOutcome::PrivateOrUnavailable {
                workshop_id: WorkshopId(5102),
                source: MetadataSource::SteamKit,
                observed_at: now + chrono::Duration::seconds(60),
                reason: None,
            },
            listed: false,
            consumer_appid: None,
        }])
        .unwrap();

    // 5103: Locally unlisted (is_listed = false)
    let mut unlisted_seed = sample_item(5103, "Unlisted 5103", 100, None);
    unlisted_seed.fetched_at = now + chrono::Duration::seconds(60);
    state
        .repo
        .apply_upstream_outcomes(&[WorkshopObservation {
            outcome: WorkshopFetchOutcome::Found {
                item: unlisted_seed,
            },
            listed: false,
            consumer_appid: None,
        }])
        .unwrap();

    // 5105: Locally cached creator_name
    let mut known_creator = sample_item(5105, "Creator Enrich 5105", 100, None);
    known_creator.creator_name = Some("KnownMapper".into());
    state.repo.upsert_item(&known_creator, false, true).unwrap();

    // 5107: Canonical English item already indexed locally
    let canonical = sample_item(5107, "Canonical English Map", 100, None);
    state.repo.upsert_item(&canonical, false, true).unwrap();

    let mut s5101 = sample_item(5101, "Steam Title 5101", 200, None);
    s5101.fetched_at = now;
    let mut s5102 = sample_item(5102, "Leaked Private 5102", 200, None);
    s5102.fetched_at = now;
    let mut s5103 = sample_item(5103, "Leaked Unlisted 5103", 200, None);
    s5103.fetched_at = now;
    let mut s5104 = sample_item(5104, "Wrong App 5104", 200, None);
    s5104.fetched_at = now;
    let mut s5105 = sample_item(5105, "Creator Enrich 5105", 200, None);
    s5105.creator_name = None;
    s5105.fetched_at = now + chrono::Duration::seconds(10);
    let mut s5106 = sample_item(
        5106,
        "中文新图 5106",
        200,
        Some("https://cdn.steamusercontent.com/ugc/5106.vpk"),
    );
    s5106.fetched_at = now + chrono::Duration::seconds(10);
    let mut s5107 = sample_item(5107, "中文译名地图", 200, None);
    s5107.fetched_at = now + chrono::Duration::seconds(10);

    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("Test"),
            None,
            6,
        ),
        WorkshopQueryPage {
            total: 7,
            next_cursor: None,
            outcomes: vec![
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s5101 }),
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s5102 }),
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s5103 }),
                WorkshopObservation {
                    outcome: WorkshopFetchOutcome::Found { item: s5104 },
                    listed: true,
                    consumer_appid: Some(4000),
                },
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s5105 }),
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s5106 }),
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s5107 }),
            ],
        },
    );

    let app = build_router(state.clone());
    let (status, mode, res) =
        search_with_mode(&app, "/api/v1/items/search?q=Test&lang=zh-CN", vec![]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mode.as_deref(), Some("hybrid"));

    let ids: Vec<u64> = res.items.iter().map(|i| i.workshop_id.0).collect();
    assert_eq!(ids, vec![5101, 5105, 5106, 5107]);
    assert_eq!(res.items[0].title, "Overridden Title 5101");
    assert_eq!(res.items[0].source, MetadataSource::AdminOverride);
    assert_eq!(res.items[1].creator_name.as_deref(), Some("KnownMapper"));
    assert_eq!(res.items[3].title, "中文译名地图");

    // Wait briefly for async CacheOnly warming of 5106
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while state.repo.get_item(WorkshopId(5106)).unwrap().is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    // Subsequent GET /items/5106 hits SQLite cache even when upstream fails
    upstream.set_fail_fetches(true);
    let (status, bytes) = json_request(&app, "GET", "/api/v1/items/5106", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let cached_5106: WorkshopItemRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        cached_5106.file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/5106.vpk")
    );

    // 5106 was CacheOnly-warmed so it does NOT leak onto empty public browse; 5107 kept its canonical English title!
    let (_, _, browse) = search_with_mode(&app, "/api/v1/items/search", vec![]).await;
    let browse_ids: Vec<u64> = browse.items.iter().map(|i| i.workshop_id.0).collect();
    assert!(!browse_ids.contains(&5106));
    assert_eq!(
        state
            .repo
            .get_item(WorkshopId(5107))
            .unwrap()
            .unwrap()
            .record
            .title,
        "Canonical English Map"
    );
}

#[tokio::test]
async fn hybrid_search_direct_url_long_id_fallback_timeout_and_cache_dedup() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.steam_timeout_ms = 500)
        .unwrap();

    let local_fallback_item = sample_item(6200, "Local Survival Map", 100, None);
    state
        .repo
        .upsert_item(&local_fallback_item, false, true)
        .unwrap();

    let s6101 = sample_item(
        6101,
        "Direct URL Map",
        200,
        Some("https://cdn.steamusercontent.com/ugc/6101.vpk"),
    );
    upstream.insert_item(s6101);
    upstream.insert_outcome(
        WorkshopId(6102),
        WorkshopObservation {
            outcome: WorkshopFetchOutcome::Found {
                item: sample_item(6102, "Wrong App Map", 200, None),
            },
            listed: true,
            consumer_appid: Some(4000),
        },
    );
    state
        .repo
        .apply_upstream_outcomes(&[WorkshopObservation {
            outcome: WorkshopFetchOutcome::PrivateOrUnavailable {
                workshop_id: WorkshopId(6103),
                source: MetadataSource::SteamKit,
                observed_at: Utc::now(),
                reason: None,
            },
            listed: false,
            consumer_appid: None,
        }])
        .unwrap();
    let s610400 = sample_item(610400, "Long Numeric Match", 300, None);
    upstream.insert_item(s610400);

    let s_local_text = sample_item(6201, "Steam Survival Match", 400, None);
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("Survival"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: s_local_text,
            })],
        },
    );

    let app = build_router(state);

    // 1. Direct URL lookup via fetch_details
    let (_, mode, url_res) = search_with_mode(
        &app,
        "/api/v1/items/search?q=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D6101",
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("hybrid"));
    assert_eq!(url_res.total, 1);
    assert_eq!(url_res.items[0].workshop_id, WorkshopId(6101));

    // Wrong consumer_appid and locally blocked PrivateOrUnavailable return 0 items
    let (_, _, wrong_app) = search_with_mode(
        &app,
        "/api/v1/items/search?q=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D6102",
        vec![],
    )
    .await;
    assert_eq!(wrong_app.total, 0);

    let (_, _, blocked_priv) = search_with_mode(
        &app,
        "/api/v1/items/search?q=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D6103",
        vec![],
    )
    .await;
    assert_eq!(blocked_priv.total, 0);
    assert_eq!(upstream.fetch_count(WorkshopId(6103)), 0);

    // 2. 6+ digit ID lookup prepends tier-0 exact hit
    let (_, mode, num_res) = search_with_mode(&app, "/api/v1/items/search?q=610400", vec![]).await;
    assert_eq!(mode.as_deref(), Some("hybrid"));
    assert_eq!(num_res.total, 1);
    assert_eq!(num_res.items[0].workshop_id, WorkshopId(610400));

    // 3. Repeated identical search hits in-memory cache (1 Steam RPC)
    let before = upstream.recorded_searches().len();
    let (_, mode1, r1) = search_with_mode(&app, "/api/v1/items/search?q=Survival", vec![]).await;
    let (_, mode2, r2) = search_with_mode(&app, "/api/v1/items/search?q=Survival", vec![]).await;
    assert_eq!(mode1.as_deref(), Some("hybrid"));
    assert_eq!(mode2.as_deref(), Some("hybrid"));
    assert_eq!(r1.items.len(), 2);
    assert_eq!(r2.items.len(), 2);
    assert_eq!(upstream.recorded_searches().len() - before, 1);

    // 4. Steam search failure falls back gracefully to local catalog
    upstream.set_fail_searches(true);
    let (status, mode, fb) = search_with_mode(&app, "/api/v1/items/search?q=Local", vec![]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mode.as_deref(), Some("local-fallback"));
    assert_eq!(fb.total, 1);
    assert_eq!(fb.items[0].workshop_id, WorkshopId(6200));

    // 5. Steam search timeout falls back gracefully to local catalog
    upstream.set_fail_searches(false);
    upstream.set_search_delay(Some(std::time::Duration::from_millis(800)));
    let (status, mode, to_fb) =
        search_with_mode(&app, "/api/v1/items/search?q=Local", vec![]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mode.as_deref(), Some("local-fallback"));
    assert_eq!(to_fb.total, 1);
    assert_eq!(to_fb.items[0].workshop_id, WorkshopId(6200));
}

#[tokio::test]
async fn exact_search_checks_the_consumer_app_of_public_detail_cache_rows() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    for (id, app_id) in [(610201, 4000), (610202, 550), (610203, 4000)] {
        let item = sample_item(id, "A public result", 100, None);
        if id == 610203 {
            // Older caches have confirmed listing visibility without recording the app.
            state
                .repo
                .apply_upstream_outcomes_with_policy(
                    &[WorkshopFetchOutcome::Found { item: item.clone() }.into()],
                    l4a_server::db::CatalogIndexPolicy::CacheOnly,
                )
                .unwrap();
        }
        upstream.insert_outcome(
            WorkshopId(id),
            WorkshopObservation {
                outcome: WorkshopFetchOutcome::Found { item },
                listed: true,
                consumer_appid: Some(app_id),
            },
        );
    }
    let app = build_router(state);
    for id in [610201, 610202] {
        let (status, _) =
            json_request(&app, "GET", &format!("/api/v1/items/{id}"), vec![], None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(upstream.fetch_count(WorkshopId(id)), 1);
    }
    for (id, expected) in [(610201, vec![]), (610202, vec![610202]), (610203, vec![])] {
        let query = format!("q=steam%3A%2F%2Furl%2FCommunityFilePage%2F{id}");
        assert_eq!(
            search_result_ids(&app, &query).await,
            (expected.len() as u64, expected)
        );
        assert_eq!(upstream.fetch_count(WorkshopId(id)), 1);
    }
}

#[tokio::test]
async fn catalog_backend_provider_search_forwards_language_target_and_file_type() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let mut col = sample_item(7701, "Coop Collection", 300, None);
    col.file_type = WorkshopFileType::Collection;
    col.collection_children = vec![WorkshopId(7702)];
    upstream.insert_search_page(
        SteamSearchRequest {
            query_type: QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            file_type: MATCHING_FILE_TYPE_COLLECTIONS,
            page: 1,
            num_per_page: 24,
            search_text: Some("Coop".into()),
            required_tags: vec!["Campaigns".into()],
            language: 6,
            days: None,
            search_text_target: Some(SteamSearchTarget::Title),
        },
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: col,
            })],
        },
    );

    let state = ServerState::in_memory_with_upstream("admin-key-123", upstream.clone()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = build_router(state);
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let provider =
        CatalogBackendProvider::new(format!("http://{addr}"), Arc::new(MirrorRouter::empty()));
    let resp = provider
        .search(&l4a_protocol::SearchQuery {
            query: Some("Coop".into()),
            tag: Some("Campaigns".into()),
            status: None,
            sort: None,
            page: 1,
            page_size: 24,
            language: Some("zh-CN".into()),
            search_target: Some("title".into()),
            file_type: Some(WorkshopFileType::Collection),
        })
        .await
        .unwrap();

    assert_eq!(resp.total, 1);
    assert_eq!(resp.items[0].workshop_id, WorkshopId(7701));
    assert_eq!(resp.items[0].file_type, WorkshopFileType::Collection);
    let recorded = upstream.recorded_searches();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].language, 6);
    assert_eq!(recorded[0].file_type, MATCHING_FILE_TYPE_COLLECTIONS);
    assert_eq!(
        recorded[0].search_text_target,
        Some(SteamSearchTarget::Title)
    );
}

#[tokio::test]
async fn hybrid_search_suppresses_cached_steam_hit_after_newer_restriction_or_removal() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();

    let t0 = Utc::now();
    let mut s9101 = sample_item(
        9101,
        "Restricted Later 9101",
        500,
        Some("https://cdn.steamusercontent.com/ugc/9101.vpk"),
    );
    s9101.fetched_at = t0;
    let mut s9102 = sample_item(
        9102,
        "Removed Later 9102",
        500,
        Some("https://cdn.steamusercontent.com/ugc/9102.vpk"),
    );
    s9102.fetched_at = t0;
    state.repo.upsert_item(&s9102, false, true).unwrap();

    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("Later"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 2,
            next_cursor: None,
            outcomes: vec![
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s9101 }),
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: s9102 }),
            ],
        },
    );

    let app = build_router(state.clone());
    let (_, mode1, first) = search_with_mode(&app, "/api/v1/items/search?q=Later", vec![]).await;
    assert_eq!(mode1.as_deref(), Some("hybrid"));
    assert_eq!(first.items.len(), 2);

    // 9101 becomes negative-cached PrivateOrUnavailable without a SQLite row; 9102 becomes Removed in SQLite.
    let t1 = t0 + chrono::Duration::seconds(30);
    state
        .repo
        .apply_upstream_outcomes(&[
            WorkshopObservation {
                outcome: WorkshopFetchOutcome::PrivateOrUnavailable {
                    workshop_id: WorkshopId(9101),
                    source: MetadataSource::SteamKit,
                    observed_at: t1,
                    reason: None,
                },
                listed: false,
                consumer_appid: None,
            },
            WorkshopObservation {
                outcome: WorkshopFetchOutcome::Removed {
                    workshop_id: WorkshopId(9102),
                    source: MetadataSource::SteamKit,
                    observed_at: t1,
                    reason: None,
                },
                listed: true,
                consumer_appid: None,
            },
        ])
        .unwrap();

    // Cached Steam page must now suppress both items.
    let (_, mode2, second) = search_with_mode(&app, "/api/v1/items/search?q=Later", vec![]).await;
    assert_eq!(mode2.as_deref(), Some("hybrid"));
    assert!(second.items.is_empty());
    assert_eq!(upstream.recorded_searches().len(), 1);
}

#[tokio::test]
async fn hybrid_search_keeps_deterministic_sort_offsets_across_response_pages() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    let mut local = sample_item(9200, "Local Top Sub", 100, None);
    local.subscriptions = Some(90_000);
    state.repo.upsert_item(&local, false, true).unwrap();

    let outcomes: Vec<_> = (1..=13)
        .map(|index| {
            let id = 9200 + index;
            let mut item = sample_item(id, &format!("Steam Item {id}"), 200, None);
            item.subscriptions = Some(80_000 - 1000 * index);
            WorkshopObservation::from(WorkshopFetchOutcome::Found { item })
        })
        .collect();
    insert_steam_search_results(
        &upstream,
        steam_req(
            QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            1,
            None,
            None,
            0,
        ),
        &outcomes,
    );
    let app = build_router(state);
    let mut collected = Vec::new();
    for page in 1..=14 {
        let (_, mode, resp) = search_with_mode(
            &app,
            &format!("/api/v1/items/search?page={page}&pageSize=1"),
            vec![],
        )
        .await;
        assert_eq!(mode.as_deref(), Some("hybrid"));
        assert_eq!(resp.total, 14);
        assert_eq!(resp.items.len(), 1);
        collected.push(resp.items[0].workshop_id.0);
    }
    assert_eq!(collected, (9200..=9213).collect::<Vec<_>>());
}

#[tokio::test]
async fn hybrid_search_uses_large_scan_pages_on_both_sides_of_the_old_cutoff() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();
    let app = build_router(state);

    for (query, total) in [("ScanA", 576_u64), ("ScanB", 577), ("ScanLimit", 800)] {
        let outcomes: Vec<_> = (100_000..100_000 + total)
            .map(|id| {
                WorkshopFetchOutcome::Found {
                    item: sample_item(id, "Steam scan result", 100, None),
                }
                .into()
            })
            .collect();
        insert_steam_search_results(
            &upstream,
            steam_req(
                QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
                MATCHING_FILE_TYPE_ITEMS,
                1,
                24,
                Some(query),
                None,
                0,
            ),
            &outcomes,
        );
        let page = total.div_ceil(24);
        let start = 100_000 + (page - 1) * 24;
        assert_eq!(
            search_result_ids(&app, &format!("q={query}&page={page}&pageSize=24")).await,
            (total, (start..100_000 + total).collect()),
        );
        let searches: Vec<_> = upstream
            .recorded_searches()
            .into_iter()
            .filter(|req| req.search_text.as_deref() == Some(query))
            .collect();
        assert_eq!(searches.len() as u64, 1 + total.div_ceil(100));
        assert_eq!(searches[0].num_per_page, 24);
        assert!(searches[1..].iter().all(|req| req.num_per_page == 100));
    }
}

#[tokio::test]
async fn hybrid_search_uses_native_paging_above_the_merge_limit() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let mut local = sample_item(9199, "Broad Local Map", 100, None);
    local.subscriptions = Some(90_000);
    state.repo.upsert_item(&local, false, true).unwrap();

    for (page, id) in [(1, 9201), (13, 9213)] {
        upstream.insert_search_page(
            steam_req(
                QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
                MATCHING_FILE_TYPE_ITEMS,
                page,
                1,
                Some("Broad"),
                None,
                0,
            ),
            WorkshopQueryPage {
                total: 801,
                next_cursor: None,
                outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                    item: sample_item(id, &format!("Steam Map {id}"), 200, None),
                })],
            },
        );
    }

    let app = build_router(state);
    for (page, id) in [(1, 9201), (13, 9213)] {
        let (status, mode, resp) = search_with_mode(
            &app,
            &format!("/api/v1/items/search?q=Broad&page={page}&pageSize=1"),
            vec![],
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(mode.as_deref(), Some("hybrid"));
        assert_eq!(resp.total, 801);
        assert_eq!(resp.items.len(), 1);
        assert_eq!(resp.items[0].workshop_id.0, id);
    }
    assert_eq!(upstream.recorded_searches().len(), 2);
}

#[tokio::test]
async fn hybrid_search_preserves_exact_collections_with_broad_steam_results() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();

    let mut collection = sample_item(610801, "Exact Steam Collection", 200, None);
    collection.file_type = WorkshopFileType::Collection;
    upstream.insert_item(collection);
    let outcomes: Vec<_> = (12000..12801)
        .map(|id| {
            WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: sample_item(id, "Steam text result", 100, None),
            })
        })
        .collect();
    insert_steam_search_results(
        &upstream,
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            2,
            Some("610801"),
            None,
            0,
        ),
        &outcomes,
    );

    let mut indexed_collection = sample_item(610802, "Exact Indexed Collection", 200, None);
    indexed_collection.file_type = WorkshopFileType::Collection;
    state
        .repo
        .upsert_item(&indexed_collection, false, true)
        .unwrap();
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            2,
            Some("610802"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 2401,
            next_cursor: None,
            outcomes: outcomes[..2].to_vec(),
        },
    );

    let app = build_router(state);
    for (params, total, ids) in [
        ("q=610801&pageSize=2", 802, vec![610801, 12000]),
        ("q=610801&pageSize=2&page=2", 802, vec![12001, 12002]),
        ("q=610802&pageSize=2", 1, vec![610802]),
        ("q=610802&pageSize=2&page=1500", 1, vec![]),
        (
            "q=610802&pageSize=2&fileType=item",
            2401,
            vec![12000, 12001],
        ),
    ] {
        assert_eq!(
            search_result_ids(&app, params).await,
            (total, ids),
            "{params}"
        );
    }
    assert!(upstream.fetch_count(WorkshopId(610801)) > 0);
    assert_eq!(upstream.fetch_count(WorkshopId(610802)), 0);
}

#[tokio::test]
async fn hybrid_search_paginates_relevance_after_deduping_promotions_and_first_page_matches() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    for id in [9301, 9302] {
        let item = sample_item(id, "ExactTitle", 100, None);
        state.repo.upsert_item(&item, false, true).unwrap();
    }

    let outcomes: Vec<_> = (9301..=9313)
        .map(|id| {
            WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: sample_item(id, &format!("Steam Map {id}"), 200, None),
            })
        })
        .collect();
    insert_steam_search_results(
        &upstream,
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            1,
            Some("ExactTitle"),
            None,
            0,
        ),
        &outcomes,
    );

    let app = build_router(state);
    let expected = [9302, 9301].into_iter().chain(9303..=9313);
    for (idx, id) in expected.enumerate() {
        let (_, mode, resp) = search_with_mode(
            &app,
            &format!(
                "/api/v1/items/search?q=ExactTitle&pageSize=1&page={}",
                idx + 1
            ),
            vec![],
        )
        .await;
        assert_eq!(mode.as_deref(), Some("hybrid"));
        assert_eq!(resp.total, 13);
        assert_eq!(resp.items.len(), 1);
        assert_eq!(resp.items[0].workshop_id.0, id);
    }
}

#[tokio::test]
async fn hybrid_search_deduplicates_a_large_steam_order_result_set_before_the_local_tail() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    for id in [10000, 10150, 11000] {
        let item = sample_item(id, &format!("Overlap Map {id}"), 100, None);
        state.repo.upsert_item(&item, false, true).unwrap();
    }

    let insert_page = |page, size| {
        let start = 10000 + u64::from((page - 1) * size);
        let end = (start + u64::from(size)).min(10241);
        upstream.insert_search_page(
            steam_req(
                QUERY_TYPE_RANKED_BY_VOTE,
                MATCHING_FILE_TYPE_ITEMS,
                page,
                size,
                Some("Overlap"),
                None,
                0,
            ),
            WorkshopQueryPage {
                total: 241,
                next_cursor: None,
                outcomes: (start..end)
                    .map(|id| {
                        WorkshopObservation::from(WorkshopFetchOutcome::Found {
                            item: sample_item(id, &format!("Overlap Map {id}"), 200, None),
                        })
                    })
                    .collect(),
            },
        );
    };
    insert_page(1, 10);
    for page in 1..=3 {
        insert_page(page, 100);
    }

    let app = build_router(state);
    for (page, expected) in [
        (1, (10000..10010).collect()),
        (25, vec![10240, 11000]),
        (26, Vec::new()),
    ] {
        assert_eq!(
            search_result_ids(
                &app,
                &format!("q=Overlap&sort=toprated&page={page}&pageSize=10"),
            )
            .await,
            (242, expected),
        );
    }
}

#[tokio::test]
async fn hybrid_search_deduplicates_deep_local_matches_before_paging() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    for idx in 0..612u64 {
        let mut item = sample_item(
            80_000 + idx,
            &format!("Other Campaign {idx}"),
            1_700_000_000 + idx as i64,
            None,
        );
        item.description = Some("DeepReach supplemental".into());
        item.subscriptions = Some(1_000 - idx);
        state.repo.upsert_item(&item, false, true).unwrap();
    }

    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            24,
            Some("DeepReach"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 2,
            next_cursor: None,
            outcomes: vec![
                WorkshopObservation::from(WorkshopFetchOutcome::Found {
                    item: sample_item(89_001, "DeepReach Steam One", 2_000, None),
                }),
                WorkshopObservation::from(WorkshopFetchOutcome::Found {
                    item: sample_item(80_600, "DeepReach Steam Two", 2_000, None),
                }),
            ],
        },
    );
    let app = build_router(state);
    let (_, mode1, p1) = search_with_mode(
        &app,
        "/api/v1/items/search?q=DeepReach&page=1&pageSize=24",
        vec![],
    )
    .await;
    assert_eq!(mode1.as_deref(), Some("hybrid"));
    assert_eq!(p1.total, 613);
    assert_eq!(p1.items.len(), 24);

    let (_, mode, resp) = search_with_mode(
        &app,
        "/api/v1/items/search?q=DeepReach&page=26&pageSize=24",
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("hybrid"));
    assert_eq!(resp.total, 613);
    assert_eq!(
        resp.items
            .iter()
            .map(|item| item.workshop_id.0)
            .collect::<Vec<_>>(),
        (80_598..80_612)
            .filter(|&id| id != 80_600)
            .collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn hybrid_search_persists_confirmed_restrictions_without_cache_warming() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();
    let now = Utc::now();
    for (id, title) in [
        (9401, "Became Unlisted"),
        (9403, "Became Private"),
        (9404, "Still Public"),
    ] {
        let mut item = sample_item(id, title, 100, Some("https://example.test/map.vpk"));
        item.fetched_at = now;
        state.repo.upsert_item(&item, false, true).unwrap();
    }

    let mut steam_unlisted = sample_item(9401, "Became Unlisted", 200, None);
    steam_unlisted.subscriptions = Some(50_000);
    steam_unlisted.fetched_at = now + chrono::Duration::seconds(30);
    let mut steam_public = sample_item(9402, "Public Remaining", 200, None);
    steam_public.subscriptions = Some(10_000);
    let mut stale_unlisted = sample_item(9404, "Still Public", 99, None);
    stale_unlisted.fetched_at = now + chrono::Duration::seconds(30);

    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            None,
            None,
            6,
        ),
        WorkshopQueryPage {
            total: 4,
            next_cursor: None,
            outcomes: vec![
                WorkshopObservation {
                    outcome: WorkshopFetchOutcome::Found {
                        item: steam_unlisted,
                    },
                    listed: false,
                    consumer_appid: Some(550),
                },
                WorkshopObservation::from(WorkshopFetchOutcome::Found { item: steam_public }),
                WorkshopObservation::from(WorkshopFetchOutcome::PrivateOrUnavailable {
                    workshop_id: WorkshopId(9403),
                    source: MetadataSource::SteamKit,
                    observed_at: now + chrono::Duration::seconds(30),
                    reason: None,
                }),
                WorkshopObservation {
                    outcome: WorkshopFetchOutcome::Found {
                        item: stale_unlisted,
                    },
                    listed: false,
                    consumer_appid: Some(550),
                },
            ],
        },
    );

    let app = build_router(state.clone());
    let (_, mode, resp) = search_with_mode(
        &app,
        "/api/v1/items/search?sort=subscriptions&lang=zh-CN",
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("hybrid"));
    assert_eq!(resp.total, 2);
    assert_eq!(
        resp.items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9402, 9404]
    );
    assert!(state.repo.get_item(WorkshopId(9402)).unwrap().is_none());
    assert_eq!(
        state
            .repo
            .get_item(WorkshopId(9401))
            .unwrap()
            .unwrap()
            .is_listed,
        Some(false)
    );
    let private = state
        .repo
        .get_item(WorkshopId(9403))
        .unwrap()
        .unwrap()
        .record;
    assert_eq!(private.status, WorkshopItemStatus::PrivateOrUnavailable);
    assert_eq!(private.title, "Workshop #9403");
    assert!(private.file_url.is_none());

    upstream.set_fail_searches(true);
    let (_, mode, fallback) = search_with_mode(&app, "/api/v1/items/search?q=Became", vec![]).await;
    assert_eq!(mode.as_deref(), Some("local-fallback"));
    assert_eq!(fallback.total, 0);
    assert_eq!(
        search_result_ids(&app, "q=Became&sort=title").await,
        (0, vec![])
    );
    assert_eq!(
        search_result_ids(&app, "q=Still&sort=title").await,
        (1, vec![9404])
    );
}

#[tokio::test]
async fn hybrid_search_shares_single_timeout_budget_across_multi_page_fetches() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.steam_timeout_ms = 800)
        .unwrap();

    let mut local = sample_item(9450, "Budget Local Item", 100, None);
    local.subscriptions = Some(500);
    state.repo.upsert_item(&local, false, true).unwrap();

    for p in 1..=3u32 {
        let mut item = sample_item(9450 + u64::from(p), &format!("Steam P{p}"), 200, None);
        item.subscriptions = Some(10_000 - u64::from(p) * 100);
        upstream.insert_search_page(
            steam_req(
                QUERY_TYPE_RANKED_BY_TOTAL_UNIQUE_SUBSCRIPTIONS,
                MATCHING_FILE_TYPE_ITEMS,
                p,
                1,
                None,
                None,
                0,
            ),
            WorkshopQueryPage {
                total: 3,
                next_cursor: None,
                outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                    item,
                })],
            },
        );
    }

    upstream.set_search_delay(Some(std::time::Duration::from_millis(500)));
    let app = build_router(state);
    let started = std::time::Instant::now();
    let (status, mode, resp) = search_with_mode(
        &app,
        "/api/v1/items/search?sort=subscriptions&page=3&pageSize=1",
        vec![],
    )
    .await;
    let elapsed = started.elapsed();

    assert_eq!(status, StatusCode::OK);
    assert_eq!(mode.as_deref(), Some("local-fallback"));
    assert!(
        upstream.recorded_searches().len() >= 2,
        "expected page 1 to complete and subsequent pages to share the same budget"
    );
    assert!(
        elapsed < std::time::Duration::from_millis(1400),
        "expected shared timeout budget around 800ms, took {elapsed:?}"
    );
    assert_eq!(resp.total, 1);
}

#[tokio::test]
async fn hybrid_search_falls_back_when_required_steam_page_fails() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    state
        .repo
        .upsert_item(
            &sample_item(9471, "MultiPage Fallback A", 200, None),
            false,
            true,
        )
        .unwrap();
    state
        .repo
        .upsert_item(
            &sample_item(9472, "MultiPage Fallback B", 100, None),
            false,
            true,
        )
        .unwrap();

    let first_page = WorkshopQueryPage {
        total: 101,
        next_cursor: None,
        outcomes: vec![WorkshopObservation::from(
            WorkshopFetchOutcome::PrivateOrUnavailable {
                workshop_id: WorkshopId(9471),
                source: MetadataSource::SteamKit,
                observed_at: Utc::now() + chrono::Duration::seconds(30),
                reason: None,
            },
        )],
    };
    for size in [1, 100] {
        upstream.insert_search_page(
            steam_req(
                QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
                MATCHING_FILE_TYPE_ITEMS,
                1,
                size,
                Some("MultiPage"),
                None,
                0,
            ),
            first_page.clone(),
        );
    }
    upstream.fail_search_request(steam_req(
        QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
        MATCHING_FILE_TYPE_ITEMS,
        2,
        100,
        Some("MultiPage"),
        None,
        0,
    ));

    let app = build_router(state);
    let (status, mode, resp) = search_with_mode(
        &app,
        "/api/v1/items/search?q=MultiPage&page=1&pageSize=1",
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mode.as_deref(), Some("local-fallback"));
    assert_eq!(resp.total, 1);
    assert_eq!(resp.items[0].workshop_id, WorkshopId(9472));
}

#[tokio::test]
async fn hybrid_search_checks_indexed_exact_id_independently_of_the_requested_page() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let exact = sample_item(610400, "Indexed exact ID", 200, None);
    state.repo.upsert_item(&exact, false, true).unwrap();
    upstream.insert_item(exact);
    let mut prefix_match = sample_item(6104001, "Popular prefix match", 100, None);
    prefix_match.subscriptions = Some(10_000);
    state.repo.upsert_item(&prefix_match, false, true).unwrap();

    let app = build_router(state);
    for (page, expected) in [(1, 6104001), (2, 610400)] {
        assert_eq!(
            search_result_ids(
                &app,
                &format!("q=610400&sort=subscriptions&page={page}&pageSize=1"),
            )
            .await,
            (2, vec![expected]),
        );
    }
    assert_eq!(upstream.fetch_count(WorkshopId(610400)), 0);
}

#[tokio::test]
async fn hybrid_search_keeps_steam_hits_with_localized_tag_display_names() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    let mut item = sample_item(9491, "Localized Tag Campaign", 200, None);
    item.tags = vec!["战役".into()];
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("Campaign"),
            Some("Campaigns"),
            6,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item,
            })],
        },
    );

    let app = build_router(state);
    let (_, mode, resp) = search_with_mode(
        &app,
        "/api/v1/items/search?q=Campaign&tag=Campaigns&lang=zh-CN",
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("hybrid"));
    assert_eq!(resp.total, 1);
    assert_eq!(resp.items[0].workshop_id, WorkshopId(9491));
}

#[tokio::test]
async fn hybrid_search_respects_enable_read_through_switch_for_exact_lookups() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.sync.enable_read_through = false)
        .unwrap();

    upstream.insert_item(sample_item(6501, "Blocked Read Through URL", 300, None));
    upstream.insert_item(sample_item(
        650100,
        "Blocked Read Through Numeric",
        300,
        None,
    ));
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("TextAllowed"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: sample_item(6502, "TextAllowed Steam Item", 300, None),
            })],
        },
    );

    let app = build_router(state.clone());
    let (_, url_mode, url_resp) = search_with_mode(
        &app,
        "/api/v1/items/search?q=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D6501",
        vec![],
    )
    .await;
    assert_eq!(url_mode.as_deref(), Some("local"));
    assert_eq!(url_resp.total, 0);
    assert_eq!(upstream.fetch_count(WorkshopId(6501)), 0);
    assert!(state.repo.get_item(WorkshopId(6501)).unwrap().is_none());

    let (_, _, num_resp) = search_with_mode(&app, "/api/v1/items/search?q=650100", vec![]).await;
    assert_eq!(num_resp.total, 0);
    assert_eq!(upstream.fetch_count(WorkshopId(650100)), 0);

    let (_, text_mode, text_resp) =
        search_with_mode(&app, "/api/v1/items/search?q=TextAllowed", vec![]).await;
    assert_eq!(text_mode.as_deref(), Some("hybrid"));
    assert_eq!(text_resp.total, 1);
    assert_eq!(text_resp.items[0].workshop_id, WorkshopId(6502));
}

#[tokio::test]
async fn hybrid_search_omitting_file_type_excludes_indexed_collections() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.cache_ttl_secs = 0)
        .unwrap();

    let mut col = sample_item(9701, "Coop Collection Mega", 300, None);
    col.file_type = WorkshopFileType::Collection;
    state.repo.upsert_item(&col, false, true).unwrap();
    state
        .repo
        .upsert_item(&sample_item(9702, "Coop Item Map", 200, None), false, true)
        .unwrap();

    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("Coop"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: sample_item(9703, "Coop Steam Item", 400, None),
            })],
        },
    );

    let app = build_router(state);
    let (_, mode, items_only) = search_with_mode(&app, "/api/v1/items/search?q=Coop", vec![]).await;
    assert_eq!(mode.as_deref(), Some("hybrid"));
    let hybrid_ids: Vec<u64> = items_only.items.iter().map(|i| i.workshop_id.0).collect();
    assert!(!hybrid_ids.contains(&9701));
    assert!(hybrid_ids.contains(&9702));
    assert!(hybrid_ids.contains(&9703));

    upstream.set_fail_searches(true);
    let (_, fb_mode, fb) = search_with_mode(&app, "/api/v1/items/search?q=Coop", vec![]).await;
    assert_eq!(fb_mode.as_deref(), Some("local-fallback"));
    assert_eq!(
        fb.items.iter().map(|i| i.workshop_id.0).collect::<Vec<_>>(),
        vec![9702]
    );

    let (_, _, col_res) = search_with_mode(
        &app,
        "/api/v1/items/search?q=Coop&fileType=collection&sort=title",
        vec![],
    )
    .await;
    assert_eq!(
        col_res
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9701]
    );
}

#[tokio::test]
async fn hybrid_search_sets_vary_accept_language_while_preserving_cors() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let app = build_router(state);

    let (status, resp_headers, _) = raw_request(
        &app,
        "GET",
        "/api/v1/items/search?q=VaryTest",
        vec![("Origin", "https://example.test")],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        resp_headers
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok()),
        Some("*")
    );
    let vary_tokens: Vec<String> = resp_headers
        .get_all(header::VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    assert!(
        vary_tokens.iter().any(|t| t == "accept-language"),
        "missing accept-language in Vary: {vary_tokens:?}"
    );
    assert!(
        vary_tokens.iter().any(|t| t == "origin"),
        "CORS vary token lost: {vary_tokens:?}"
    );
}

#[tokio::test]
async fn hybrid_search_native_page_keeps_steam_results_with_exact_id_and_skips_out_of_range_pages()
{
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    upstream.insert_item(sample_item(610999, "Exact Steam Hit", 400, None));
    for (page, ids) in [(1, vec![9901, 9902]), (2, vec![610999, 9903])] {
        upstream.insert_search_page(
            steam_req(
                QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
                MATCHING_FILE_TYPE_ITEMS,
                page,
                2,
                Some("610999"),
                None,
                0,
            ),
            WorkshopQueryPage {
                total: 2500,
                next_cursor: None,
                outcomes: ids
                    .into_iter()
                    .map(|id| {
                        WorkshopObservation::from(WorkshopFetchOutcome::Found {
                            item: sample_item(id, &format!("Broad Steam {id}"), 200, None),
                        })
                    })
                    .collect(),
            },
        );
    }

    let app = build_router(state);
    let (_, mode1, p1) = search_with_mode(
        &app,
        "/api/v1/items/search?q=610999&page=1&pageSize=2",
        vec![],
    )
    .await;
    assert_eq!(mode1.as_deref(), Some("hybrid"));
    assert_eq!(p1.total, 2500);
    assert_eq!(
        p1.items.iter().map(|i| i.workshop_id.0).collect::<Vec<_>>(),
        vec![9901, 9902]
    );

    let (_, mode2, p2) = search_with_mode(
        &app,
        "/api/v1/items/search?q=610999&page=2&pageSize=2",
        vec![],
    )
    .await;
    assert_eq!(mode2.as_deref(), Some("hybrid"));
    assert_eq!(p2.total, 2500);
    assert_eq!(
        p2.items.iter().map(|i| i.workshop_id.0).collect::<Vec<_>>(),
        vec![610999, 9903]
    );

    let searches_before = upstream.recorded_searches().len();
    let (_, mode_oob, oob) = search_with_mode(
        &app,
        "/api/v1/items/search?q=610999&page=5000&pageSize=2",
        vec![],
    )
    .await;
    assert_eq!(mode_oob.as_deref(), Some("hybrid"));
    assert_eq!(oob.total, 2500);
    assert!(oob.items.is_empty());
    assert_eq!(upstream.recorded_searches().len(), searches_before);
}

#[tokio::test]
async fn hybrid_search_admin_override_rescues_restricted_items_and_blocks_private_overrides() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    state
        .repo
        .upsert_item(&sample_item(9801, "Old Map 9801", 100, None), false, true)
        .unwrap();
    state
        .repo
        .apply_admin_override(
            WorkshopId(9801),
            "admin",
            l4a_protocol::AdminItemOverrideRequest {
                status: WorkshopItemStatus::Active,
                title: Some("Rescued Override 9801".into()),
                description: None,
                file_url: Some("https://mirror.example.com/9801.vpk".into()),
                preview_url: None,
                dependencies: None,
                reason: Some("Restore removed map".into()),
            },
        )
        .unwrap();

    state
        .repo
        .upsert_item(
            &sample_item(
                9802,
                "Secret Private Override",
                100,
                Some("https://secret.example.com/9802.vpk"),
            ),
            false,
            true,
        )
        .unwrap();
    state
        .repo
        .apply_admin_override(
            WorkshopId(9802),
            "admin",
            l4a_protocol::AdminItemOverrideRequest {
                status: WorkshopItemStatus::PrivateOrUnavailable,
                title: Some("Secret Private Override".into()),
                description: None,
                file_url: Some("https://secret.example.com/9802.vpk".into()),
                preview_url: None,
                dependencies: None,
                reason: Some("Admin hide".into()),
            },
        )
        .unwrap();

    // Complete mode: Steam returns 9801 as Removed and 9802 as Active
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("Rescued"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 2,
            next_cursor: None,
            outcomes: vec![
                WorkshopObservation::from(WorkshopFetchOutcome::Removed {
                    workshop_id: WorkshopId(9801),
                    source: MetadataSource::SteamKit,
                    observed_at: Utc::now() + chrono::Duration::seconds(30),
                    reason: None,
                }),
                WorkshopObservation::from(WorkshopFetchOutcome::Found {
                    item: sample_item(9802, "Leaked Steam 9802", 200, None),
                }),
            ],
        },
    );

    // NativePage mode: a broad query with the same observations
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("NativeOverride"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 2500,
            next_cursor: None,
            outcomes: vec![
                WorkshopObservation::from(WorkshopFetchOutcome::Removed {
                    workshop_id: WorkshopId(9801),
                    source: MetadataSource::SteamKit,
                    observed_at: Utc::now() + chrono::Duration::seconds(30),
                    reason: None,
                }),
                WorkshopObservation::from(WorkshopFetchOutcome::Found {
                    item: sample_item(9802, "Leaked Steam 9802", 200, None),
                }),
            ],
        },
    );

    let app = build_router(state);
    for q in ["Rescued", "NativeOverride"] {
        let (_, mode, resp) =
            search_with_mode(&app, &format!("/api/v1/items/search?q={q}"), vec![]).await;
        assert_eq!(mode.as_deref(), Some("hybrid"));
        assert_eq!(
            resp.items.iter().map(|i| i.workshop_id.0).collect::<Vec<_>>(),
            vec![9801],
            "query {q} should rescue active AdminOverride 9801 and block private AdminOverride 9802"
        );
        assert_eq!(resp.items[0].title, "Rescued Override 9801");
        assert_eq!(resp.items[0].source, MetadataSource::AdminOverride);
    }
}

#[tokio::test]
async fn hybrid_search_restrictions_preserve_canonical_english_and_skip_inserting_unknown_unlisted()
{
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();

    let now = Utc::now();
    let mut existing = sample_item(9811, "Canonical English Unlisted", 100, None);
    existing.fetched_at = now;
    state.repo.upsert_item(&existing, false, true).unwrap();

    let mut localized_unlisted = sample_item(9811, "中文未列出译名", 200, None);
    localized_unlisted.fetched_at = now + chrono::Duration::seconds(30);
    let mut unknown_unlisted = sample_item(9812, "Never Cached Unlisted", 200, None);
    unknown_unlisted.fetched_at = now + chrono::Duration::seconds(30);

    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("PreserveCanonical"),
            None,
            6,
        ),
        WorkshopQueryPage {
            total: 2,
            next_cursor: None,
            outcomes: vec![
                WorkshopObservation {
                    outcome: WorkshopFetchOutcome::Found {
                        item: localized_unlisted,
                    },
                    listed: false,
                    consumer_appid: Some(550),
                },
                WorkshopObservation {
                    outcome: WorkshopFetchOutcome::Found {
                        item: unknown_unlisted,
                    },
                    listed: false,
                    consumer_appid: Some(550),
                },
            ],
        },
    );

    let app = build_router(state.clone());
    let (_, mode, resp) = search_with_mode(
        &app,
        "/api/v1/items/search?q=PreserveCanonical&lang=zh-CN",
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("hybrid"));
    assert!(resp.items.is_empty());

    let updated = state.repo.get_item(WorkshopId(9811)).unwrap().unwrap();
    assert_eq!(updated.is_listed, Some(false));
    assert_eq!(updated.record.title, "Canonical English Unlisted");
    assert!(state.repo.get_item(WorkshopId(9812)).unwrap().is_none());
}

#[tokio::test]
async fn hybrid_search_handles_empty_params_unknown_status_exact_collection_trend_and_promoted_freshness(
) {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    // 1. Unknown status item
    let mut unknown_item = sample_item(9821, "Unknown Status Item", 100, None);
    unknown_item.status = WorkshopItemStatus::Unknown;
    state.repo.upsert_item(&unknown_item, false, true).unwrap();

    // 2. Local item for deterministic local_with_exact sort check
    let mut prefix_popular = sample_item(6106001, "Popular Prefix Match", 100, None);
    prefix_popular.subscriptions = Some(50_000);
    state
        .repo
        .upsert_item(&prefix_popular, false, true)
        .unwrap();
    let mut exact_low_subs = sample_item(610600, "Exact Low Subs", 200, None);
    exact_low_subs.subscriptions = Some(10);
    upstream.insert_item(exact_low_subs);

    // 3. Description-only numeric lookup must skip exact GetDetails
    upstream.insert_item(sample_item(610500, "Title Only 610500", 200, None));

    // 4. Bare 6+ digit collection lookup without explicit fileType
    let mut col = sample_item(349900, "Numeric Collection", 300, None);
    col.file_type = WorkshopFileType::Collection;
    upstream.insert_item(col);

    // 5. Empty-query sort=trend must not append old local items
    let mut steam_trend = sample_item(9825, "Trending Map", 400, None);
    steam_trend.subscriptions = Some(1_000);
    upstream.insert_search_page(
        SteamSearchRequest {
            query_type: QUERY_TYPE_RANKED_BY_TREND,
            file_type: MATCHING_FILE_TYPE_ITEMS,
            page: 1,
            num_per_page: 30,
            search_text: None,
            required_tags: Vec::new(),
            language: 0,
            days: Some(7),
            search_text_target: None,
        },
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: steam_trend,
            })],
        },
    );

    // 6. A promoted match beyond the first response page keeps its localized Steam metadata.
    state
        .repo
        .upsert_item(&sample_item(9832, "PromoFresh", 100, None), false, true)
        .unwrap();
    insert_steam_search_results(
        &upstream,
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            1,
            Some("PromoFresh"),
            None,
            6,
        ),
        &[
            WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: sample_item(9831, "Steam First Page", 200, None),
            }),
            WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: sample_item(9832, "中文新鲜标题", 300, None),
            }),
        ],
    );

    let app = build_router(state);

    // Empty documented query params succeed with 200 OK
    let (status, _, _) = search_with_mode(
        &app,
        "/api/v1/items/search?q=&tag=&status=&sort=&page=&pageSize=&lang=&searchTarget=&fileType=",
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Oversized query is rejected with 400 Bad Request
    let long_q = "a".repeat(600);
    let (bad_status, _) = json_request(
        &app,
        "GET",
        &format!("/api/v1/items/search?q={long_q}"),
        vec![],
        None,
    )
    .await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST);

    // status=unknown routes to local mode
    let (_, unk_mode, unk_resp) =
        search_with_mode(&app, "/api/v1/items/search?status=unknown", vec![]).await;
    assert_eq!(unk_mode.as_deref(), Some("local"));
    assert_eq!(
        unk_resp
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9821]
    );

    // searchTarget=description skips exact GetDetails lookup
    let (_, _, desc_resp) = search_with_mode(
        &app,
        "/api/v1/items/search?q=610500&searchTarget=description",
        vec![],
    )
    .await;
    assert_eq!(desc_resp.total, 0);
    assert_eq!(upstream.fetch_count(WorkshopId(610500)), 0);

    // Bare 6+ digit collection ID lookup returns the collection
    let (_, _, col_resp) = search_with_mode(&app, "/api/v1/items/search?q=349900", vec![]).await;
    assert_eq!(col_resp.total, 1);
    assert_eq!(col_resp.items[0].workshop_id, WorkshopId(349900));
    assert_eq!(col_resp.items[0].file_type, WorkshopFileType::Collection);

    // Empty-query sort=trend uses native Steam results without appending local DB
    let (_, trend_mode, trend_resp) =
        search_with_mode(&app, "/api/v1/items/search?sort=trend", vec![]).await;
    assert_eq!(trend_mode.as_deref(), Some("hybrid"));
    assert_eq!(trend_resp.total, 1);
    assert_eq!(
        trend_resp
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9825]
    );

    // The promoted local hit keeps the fresh localized Steam title.
    let (_, promo_mode, promo_resp) = search_with_mode(
        &app,
        "/api/v1/items/search?q=PromoFresh&page=1&pageSize=1&lang=zh-CN",
        vec![],
    )
    .await;
    assert_eq!(promo_mode.as_deref(), Some("hybrid"));
    assert_eq!(promo_resp.items[0].workshop_id, WorkshopId(9832));
    assert_eq!(promo_resp.items[0].title, "中文新鲜标题");

    // Deterministic sort on local_with_exact orders by subscriptions instead of forcing exact first
    upstream.set_fail_searches(true);
    let (_, fb_mode, fb_resp) = search_with_mode(
        &app,
        "/api/v1/items/search?q=610600&sort=subscriptions",
        vec![],
    )
    .await;
    assert_eq!(fb_mode.as_deref(), Some("local-fallback"));
    assert_eq!(
        fb_resp
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![6106001, 610600]
    );
}

#[tokio::test]
async fn hybrid_search_coalesces_concurrent_requests_and_isolates_leader_timeout() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.steam_timeout_ms = 1000)
        .unwrap();

    let outcomes: Vec<_> = (9851..=9951)
        .map(|id| {
            WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: sample_item(id, &format!("Coalesce {id}"), 200, None),
            })
        })
        .collect();
    insert_steam_search_results(
        &upstream,
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            100,
            Some("Coalesce"),
            None,
            0,
        ),
        &outcomes,
    );

    // 600ms per RPC with a 1000ms budget: Request A spends 600ms on page 1, leaving only ~400ms
    // when it starts page 2. Request B waits deterministically until page 2 enters upstream
    // (guaranteeing page 1 is cached and page 2 is inflight) and joins page 2.
    // Because the leader runs with the full 1000ms steam_timeout (not A's ~400ms remainder), B succeeds!
    let page2_started = upstream.notify_on_search_page_start(2);
    upstream.set_search_delay(Some(std::time::Duration::from_millis(600)));
    let app = build_router(state);

    let app_a = app.clone();
    let app_b = app.clone();
    let task_a = tokio::spawn(async move {
        search_with_mode(
            &app_a,
            "/api/v1/items/search?q=Coalesce&page=1&pageSize=100",
            vec![],
        )
        .await
    });
    let task_b = tokio::spawn(async move {
        page2_started.notified().await;
        search_with_mode(
            &app_b,
            "/api/v1/items/search?q=Coalesce&page=2&pageSize=100",
            vec![],
        )
        .await
    });

    let ((_, mode_a, _), (_, mode_b, resp_b)) = tokio::try_join!(task_a, task_b).unwrap();
    assert_eq!(mode_a.as_deref(), Some("local-fallback"));
    assert_eq!(mode_b.as_deref(), Some("hybrid"));
    assert_eq!(resp_b.total, 101);
    assert_eq!(resp_b.items[0].workshop_id, WorkshopId(9951));
    assert_eq!(upstream.recorded_searches().len(), 2);
}

#[tokio::test]
async fn unlisted_observations_for_unknown_items_suppress_cached_search_hits_without_blocking_by_id_lookup(
) {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();

    let t0 = Utc::now();
    let mut public_v1 = sample_item(
        9901,
        "Cached Public Hit 9901",
        100,
        Some("https://cdn.steamusercontent.com/ugc/9901_v1.vpk"),
    );
    public_v1.fetched_at = t0;

    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("CachedPublicHit"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: public_v1,
            })],
        },
    );

    let app = build_router(state.clone());
    // 1. Prime the Steam page cache without inserting 9901 into SQLite.
    let (_, mode1, first) =
        search_with_mode(&app, "/api/v1/items/search?q=CachedPublicHit", vec![]).await;
    assert_eq!(mode1.as_deref(), Some("hybrid"));
    assert_eq!(first.items.len(), 1);
    assert!(state.repo.get_item(WorkshopId(9901)).unwrap().is_none());

    // 2. Another search observes 9901 as unlisted at t1 > t0 (and revision 200).
    let mut unlisted_v2 = sample_item(
        9901,
        "Cached Public Hit 9901",
        200,
        Some("https://cdn.steamusercontent.com/ugc/9901_v2.vpk"),
    );
    unlisted_v2.fetched_at = t0 + chrono::Duration::seconds(30);
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("ObserveUnlisted"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation {
                outcome: WorkshopFetchOutcome::Found {
                    item: unlisted_v2.clone(),
                },
                listed: false,
                consumer_appid: Some(550),
            }],
        },
    );

    let (_, _, second) =
        search_with_mode(&app, "/api/v1/items/search?q=ObserveUnlisted", vec![]).await;
    assert!(second.items.is_empty());
    // Still no SQLite row created for unknown unlisted item:
    assert!(state.repo.get_item(WorkshopId(9901)).unwrap().is_none());

    // 3. Re-querying the cached first page must now suppress 9901 via the search-only marker.
    let (_, mode3, cached_after_unlisted) =
        search_with_mode(&app, "/api/v1/items/search?q=CachedPublicHit", vec![]).await;
    assert_eq!(mode3.as_deref(), Some("hybrid"));
    assert!(cached_after_unlisted.items.is_empty());
    assert_eq!(upstream.recorded_searches().len(), 2);

    // 4. A newer RPC returning an older Steam revision (v100 < v200) is also suppressed by the marker.
    let mut lagging_public_v1 = sample_item(
        9901,
        "Cached Public Hit 9901",
        100,
        Some("https://cdn.steamusercontent.com/ugc/9901_v1.vpk"),
    );
    lagging_public_v1.fetched_at = t0 + chrono::Duration::seconds(60);
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("LaggingPublic"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: lagging_public_v1,
            })],
        },
    );
    let (_, _, lagging_res) =
        search_with_mode(&app, "/api/v1/items/search?q=LaggingPublic", vec![]).await;
    assert!(lagging_res.items.is_empty());

    // 5. By-ID and batch lookup MUST NOT be blocked by the search-only unlisted marker!
    upstream.insert_outcome(
        WorkshopId(9901),
        WorkshopObservation {
            outcome: WorkshopFetchOutcome::Found { item: unlisted_v2 },
            listed: false,
            consumer_appid: Some(550),
        },
    );
    let (get_status, get_bytes) =
        json_request(&app, "GET", "/api/v1/items/9901", vec![], None).await;
    assert_eq!(get_status, StatusCode::OK);
    let by_id: WorkshopItemRecord = serde_json::from_slice(&get_bytes).unwrap();
    assert_eq!(
        by_id.file_url.as_deref(),
        Some("https://cdn.steamusercontent.com/ugc/9901_v2.vpk")
    );
    assert_eq!(upstream.fetch_count(WorkshopId(9901)), 1);
}

#[tokio::test]
async fn overlay_enforces_steam_revision_ordering_before_relisting_unlisted_or_restricted_items() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.cache_ttl_secs = 0)
        .unwrap();

    let t0 = Utc::now();
    let mut unlisted_v200 = sample_item(
        9911,
        "Unlisted V200",
        200,
        Some("https://cdn.steamusercontent.com/ugc/9911_v200.vpk"),
    );
    unlisted_v200.fetched_at = t0;
    state
        .repo
        .apply_upstream_outcomes(&[WorkshopObservation {
            outcome: WorkshopFetchOutcome::Found {
                item: unlisted_v200,
            },
            listed: false,
            consumer_appid: Some(550),
        }])
        .unwrap();

    // A later search RPC (t0 + 60s) returns an older public revision (time_updated = 100 < 200).
    let mut stale_public_v100 = sample_item(9911, "Public V100", 100, None);
    stale_public_v100.fetched_at = t0 + chrono::Duration::seconds(60);
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("RevisionOrder"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: stale_public_v100,
            })],
        },
    );

    let app = build_router(state);
    let (_, _, stale_resp) =
        search_with_mode(&app, "/api/v1/items/search?q=RevisionOrder", vec![]).await;
    assert!(
        stale_resp.items.is_empty(),
        "older Steam revision must not override newer unlisted state"
    );

    // Once Steam returns the current/newer revision (time_updated = 200) as public at t0 + 90s, search exposes it.
    let mut relisted_v200 = sample_item(9911, "Public V200", 200, None);
    relisted_v200.fetched_at = t0 + chrono::Duration::seconds(90);
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("RevisionOrder"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 1,
            next_cursor: None,
            outcomes: vec![WorkshopObservation::from(WorkshopFetchOutcome::Found {
                item: relisted_v200,
            })],
        },
    );
    let (_, _, fresh_resp) =
        search_with_mode(&app, "/api/v1/items/search?q=RevisionOrder", vec![]).await;
    assert_eq!(fresh_resp.items.len(), 1);
    assert_eq!(fresh_resp.items[0].workshop_id, WorkshopId(9911));
}

#[tokio::test]
async fn visibility_only_update_does_not_reset_detail_ttl_for_single_or_batch_lookup() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.search.cache_steam_results = false)
        .unwrap();

    let expired_at = Utc::now() - chrono::Duration::hours(2);
    for id in [9921, 9922] {
        let mut stale_cached = sample_item(
            id,
            &format!("Stale Download {id}"),
            100,
            Some(&format!("https://cdn.example.test/{id}_expired_v1.vpk")),
        );
        stale_cached.fetched_at = expired_at;
        state.repo.upsert_item(&stale_cached, false, true).unwrap();
    }

    // Search marks both 9921 and 9922 unlisted right now without refreshing their details.
    let now = Utc::now();
    let unlisted_search_outcomes: Vec<_> = [9921, 9922]
        .into_iter()
        .map(|id| {
            let mut obs_item = sample_item(id, &format!("Stale Download {id}"), 200, None);
            obs_item.fetched_at = now;
            WorkshopObservation {
                outcome: WorkshopFetchOutcome::Found { item: obs_item },
                listed: false,
                consumer_appid: Some(550),
            }
        })
        .collect();
    upstream.insert_search_page(
        steam_req(
            QUERY_TYPE_RANKED_BY_TEXT_SEARCH,
            MATCHING_FILE_TYPE_ITEMS,
            1,
            30,
            Some("MarkUnlistedOnly"),
            None,
            0,
        ),
        WorkshopQueryPage {
            total: 2,
            next_cursor: None,
            outcomes: unlisted_search_outcomes,
        },
    );

    let app = build_router(state.clone());
    let (_, _, search_resp) =
        search_with_mode(&app, "/api/v1/items/search?q=MarkUnlistedOnly", vec![]).await;
    assert!(search_resp.items.is_empty());

    let meta_9921 = state.repo.get_item(WorkshopId(9921)).unwrap().unwrap();
    assert_eq!(meta_9921.is_listed, Some(false));
    assert_eq!(meta_9921.last_verified_at, expired_at);
    assert!(meta_9921.visibility_verified_at >= now);

    // Upstream holds fresh download URLs for both unlisted items.
    for id in [9921, 9922] {
        upstream.insert_outcome(
            WorkshopId(id),
            WorkshopObservation {
                outcome: WorkshopFetchOutcome::Found {
                    item: sample_item(
                        id,
                        &format!("Stale Download {id}"),
                        200,
                        Some(&format!("https://cdn.example.test/{id}_fresh_v2.vpk")),
                    ),
                },
                listed: false,
                consumer_appid: Some(550),
            },
        );
    }

    // Single by-ID lookup sees expired detail TTL and calls GetDetails immediately!
    let (status_single, bytes_single) =
        json_request(&app, "GET", "/api/v1/items/9921", vec![], None).await;
    assert_eq!(status_single, StatusCode::OK);
    let single_item: WorkshopItemRecord = serde_json::from_slice(&bytes_single).unwrap();
    assert_eq!(
        single_item.file_url.as_deref(),
        Some("https://cdn.example.test/9921_fresh_v2.vpk")
    );
    assert_eq!(upstream.fetch_count(WorkshopId(9921)), 1);

    // Batch lookup also sees expired detail TTL and calls GetDetails immediately!
    let (status_batch, bytes_batch) = json_request(
        &app,
        "POST",
        "/api/v1/items/batch",
        vec![],
        Some(json!({ "ids": ["9922"], "forceRefresh": false })),
    )
    .await;
    assert_eq!(status_batch, StatusCode::OK);
    let batch_resp: BatchItemsResponse = serde_json::from_slice(&bytes_batch).unwrap();
    assert_eq!(batch_resp.items.len(), 1);
    assert_eq!(
        batch_resp.items[0].file_url.as_deref(),
        Some("https://cdn.example.test/9922_fresh_v2.vpk")
    );
    assert_eq!(upstream.fetch_count(WorkshopId(9922)), 1);
}

#[tokio::test]
async fn bare_collection_id_stays_searchable_after_indexing_and_title_only_numeric_skips_id_injection(
) {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    // Indexed collection 349900, prefix item 3499001, and prefix collection 3499002.
    let mut indexed_col = sample_item(349900, "Indexed Friday Collection", 300, None);
    indexed_col.file_type = WorkshopFileType::Collection;
    state.repo.upsert_item(&indexed_col, false, true).unwrap();

    let prefix_item = sample_item(3499001, "Prefix Item", 200, None);
    state.repo.upsert_item(&prefix_item, false, true).unwrap();

    let mut prefix_col = sample_item(3499002, "Prefix Collection Excluded", 250, None);
    prefix_col.file_type = WorkshopFileType::Collection;
    state.repo.upsert_item(&prefix_col, false, true).unwrap();

    // Unindexed item 610700 (title without number) vs indexed item 610701 (title with number).
    upstream.insert_item(sample_item(610700, "Silent Forest", 400, None));
    let titled_num = sample_item(610701, "Campaign 610700 Redux", 410, None);
    state.repo.upsert_item(&titled_num, false, true).unwrap();

    let app = build_router(state);

    // 1. Bare 6+ digit collection ID matches after indexing in both hybrid and local-only sorts,
    //    without widening numeric prefix search to prefix_col (3499002).
    assert_eq!(
        search_result_ids(&app, "q=349900").await,
        (2, vec![349900, 3499001])
    );
    assert_eq!(
        search_result_ids(&app, "q=349900&sort=title").await,
        (2, vec![349900, 3499001])
    );
    // Explicit fileType=item still excludes the collection!
    assert_eq!(
        search_result_ids(&app, "q=349900&fileType=item").await,
        (1, vec![3499001])
    );
    // Explicit tag mismatch still excludes the collection!
    assert_eq!(
        search_result_ids(&app, "q=349900&tag=Survivors").await,
        (0, vec![])
    );

    // 2. searchTarget=title skips bare-ID GetDetails injection while matching titles with the number.
    assert_eq!(
        search_result_ids(&app, "q=610700&searchTarget=title").await,
        (1, vec![610701])
    );
    assert_eq!(
        search_result_ids(&app, "q=610700&searchTarget=title&sort=title").await,
        (1, vec![610701])
    );
    assert_eq!(upstream.fetch_count(WorkshopId(610700)), 0);

    // 3. Direct Workshop URL lookup still resolves 610700 even with searchTarget=title!
    assert_eq!(
        search_result_ids(
            &app,
            "q=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D610700&searchTarget=title"
        )
        .await,
        (1, vec![610700])
    );
    assert_eq!(upstream.fetch_count(WorkshopId(610700)), 1);
}

#[tokio::test]
async fn backfill_advances_across_empty_pages_and_stops_on_terminal_or_stalled_cursors() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    // Page 1 at "*" has 0 outcomes but supplies a valid new continuation cursor.
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 1,
            next_cursor: Some("cursor_page_empty_gap".into()),
            outcomes: Vec::new(),
        },
    );
    // Page 2 supplies an item and then stalls by repeating the same cursor.
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_PUBLICATION_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "cursor_page_empty_gap",
        WorkshopQueryPage {
            total: 1,
            next_cursor: Some("cursor_page_empty_gap".into()),
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: sample_item(7701, "After Empty Page", 500, None),
            }
            .into()],
        },
    );

    assert_eq!(state.sync.run_backfill_step_once().await.unwrap(), 0);
    let after_first = state.sync.status().await.unwrap();
    assert_eq!(
        after_first.backfill_cursor.as_deref(),
        Some("cursor_page_empty_gap")
    );
    assert_eq!(after_first.remote_workshop_total, Some(1));

    assert_eq!(state.sync.run_backfill_step_once().await.unwrap(), 1);
    let after_second = state.sync.status().await.unwrap();
    assert_eq!(after_second.backfill_cursor.as_deref(), Some("DONE"));
    assert_eq!(after_second.backfill_synced_total, 1);

    let app = build_router(state);
    assert_eq!(search_result_ids(&app, "").await, (1, vec![7701]));
}

#[test]
fn upgraded_v2_database_migrates_browse_expression_indexes_without_temp_btree_sort() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v2_upgrade.db");
    {
        let repo = ServerRepo::open(&path).unwrap();
        for id in 1..=5u64 {
            let mut item = sample_item(id, &format!("Browse {id}"), 100 + id as i64, None);
            item.subscriptions = (id % 2 == 0).then_some(id * 100);
            repo.upsert_item(&item, false, true).unwrap();
        }
    }
    // Simulate a v2 database that already had the legacy two-column idx_workshop_items_catalog_public.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "DROP INDEX IF EXISTS idx_workshop_items_catalog_public_v2;
             DROP INDEX IF EXISTS idx_workshop_items_catalog_relevance_v1;
             CREATE INDEX idx_workshop_items_catalog_public
                 ON workshop_items(catalog_indexed, is_listed);",
        )
        .unwrap();
    }

    // Reopen to run migrate().
    let reopened = ServerRepo::open(&path).unwrap();
    assert_eq!(reopened.search(&Default::default(), true).unwrap().total, 5);
    drop(reopened);

    let conn = rusqlite::Connection::open(&path).unwrap();
    let legacy_exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = 'idx_workshop_items_catalog_public')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!legacy_exists, "legacy 2-column index should be dropped");

    let explain = |order_by: &str| -> Vec<String> {
        let sql = format!(
            "EXPLAIN QUERY PLAN
             SELECT w.workshop_id, w.title, COALESCE(w.subscriptions, 0),
                    COALESCE(w.time_updated, 0), COALESCE(w.time_created, 0),
                    w.status = 'active', w.is_admin_override
             FROM workshop_items w
             WHERE w.catalog_indexed = 1 AND w.is_listed = 1 AND w.file_type = 'item'
             ORDER BY {order_by}
             LIMIT 30 OFFSET 0"
        );
        let mut stmt = conn.prepare(&sql).unwrap();
        stmt.query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };

    let subs_plan = explain("COALESCE(w.subscriptions, 0) DESC, w.workshop_id ASC").join(" | ");
    assert!(
        subs_plan.contains("idx_workshop_items_catalog_public_v2"),
        "expected v2 browse index in plan, got: {subs_plan}"
    );
    assert!(
        !subs_plan.contains("TEMP B-TREE"),
        "subscription browse must not sort with a temp B-tree: {subs_plan}"
    );

    let rel_plan = explain(
        "COALESCE(w.subscriptions, 0) DESC, COALESCE(w.time_updated, 0) DESC, w.workshop_id ASC",
    )
    .join(" | ");
    assert!(
        rel_plan.contains("idx_workshop_items_catalog_relevance_v1"),
        "expected relevance browse index in plan, got: {rel_plan}"
    );
    assert!(
        !rel_plan.contains("TEMP B-TREE"),
        "default relevance browse must not sort with a temp B-tree: {rel_plan}"
    );
}

#[tokio::test]
async fn search_preserves_terms_beyond_sixteen_across_hybrid_and_local_fallback() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();

    let words: Vec<String> = (1..=19).map(|i| format!("term{i:02}")).collect();
    let partial_16 = words[..16].join(" ");
    let mut all_20_words = words;
    all_20_words.push("finalkeyword".to_string());
    let full_20 = all_20_words.join(" ");

    let mut miss_tail = sample_item(9951, &partial_16, 100, None);
    miss_tail.description = Some(partial_16);
    state.repo.upsert_item(&miss_tail, false, true).unwrap();

    let mut match_all = sample_item(9952, &full_20, 200, None);
    match_all.description = None;
    state.repo.upsert_item(&match_all, false, true).unwrap();

    let app = build_router(state);
    let encoded_q = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", &full_20)
        .finish();

    // Hybrid search (empty Steam results -> local supplementation) excludes 9951 and keeps 9952.
    assert_eq!(search_result_ids(&app, &encoded_q).await, (1, vec![9952]));

    // Local fallback when Steam fails also excludes 9951 and keeps 9952.
    upstream.set_fail_searches(true);
    let (_, mode, fb_resp) = search_with_mode(
        &app,
        &format!("/api/v1/items/search?{encoded_q}&language=zh-CN"),
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("local-fallback"));
    assert_eq!(
        fb_resp
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9952]
    );
}

#[tokio::test]
async fn incremental_sync_bootstraps_skips_replays_and_retries_a_stalled_cursor() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| {
            cfg.sync.incremental_pages_per_tick = 2;
        })
        .unwrap();

    // Multi-page Workshop feed when `checkpoint` is initially `None`:
    // Page 1 ("*") -> Page 2 ("c_p2") -> Page 3 ("c_p3").
    let first = sample_item(9701, "Inc P1", 5_000, Some("https://example.test/1.vpk"));
    let second = sample_item(9702, "Inc P2", 4_900, Some("https://example.test/2.vpk"));
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 3,
            next_cursor: Some("c_p2".into()),
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: first.clone(),
            }
            .into()],
        },
    );
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "c_p2",
        WorkshopQueryPage {
            total: 3,
            next_cursor: Some("c_p3".into()),
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: second.clone(),
            }
            .into()],
        },
    );
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "c_p3",
        WorkshopQueryPage {
            total: 3,
            next_cursor: None,
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: sample_item(9703, "Inc P3 Deep History", 1_000, None),
            }
            .into()],
        },
    );

    // 1. Initial tick stops after `incremental_pages_per_tick` (2 pages) and establishes
    //    `high_water_time_updated = Some(5_000)` instead of crawling historical page 3.
    let upserted = state.sync.run_incremental_once().await.unwrap();
    assert_eq!(upserted, 2);
    assert!(state.repo.get_item(WorkshopId(9703)).unwrap().is_none());
    let sync_status = state.sync.status().await.unwrap();
    assert_eq!(sync_status.high_water_time_updated, Some(5_000));

    // 2. Make page 1 contain [5_000, 4_900] so `page_oldest (4_900) < checkpoint (5_000)`.
    //    Replaying the same observations skips the writer and unchanged
    //    `sync_state` writes, leaving `repo.write_seq()` completely untouched!
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 3,
            next_cursor: Some("c_p3".into()),
            outcomes: vec![
                WorkshopFetchOutcome::Found { item: first }.into(),
                WorkshopFetchOutcome::Found { item: second }.into(),
            ],
        },
    );
    let seq_before_replay = state.repo.write_seq();
    let replay_upserted = state.sync.run_incremental_once().await.unwrap();
    assert_eq!(replay_upserted, 0);
    assert_eq!(
        state.repo.write_seq(),
        seq_before_replay,
        "replaying the same observations must leave the SQLite writer idle"
    );

    // 3. A stall before the old checkpoint must keep that checkpoint for a retry.
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 5,
            next_cursor: Some("stalled_cursor".into()),
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: sample_item(9704, "Inc Burst 1", 6_000, None),
            }
            .into()],
        },
    );
    let stalled_page = WorkshopQueryPage {
        total: 5,
        next_cursor: Some("stalled_cursor".into()),
        outcomes: vec![WorkshopFetchOutcome::Found {
            item: sample_item(9705, "Inc Burst 2", 5_800, None),
        }
        .into()],
    };
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "stalled_cursor",
        stalled_page.clone(),
    );
    let stalled_err = state.sync.run_incremental_once().await.unwrap_err();
    assert!(stalled_err.to_string().contains("游标"));
    assert!(state.repo.get_item(WorkshopId(9704)).unwrap().is_some());
    assert!(state.repo.get_item(WorkshopId(9705)).unwrap().is_some());
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(5_000)
    );

    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "stalled_cursor",
        WorkshopQueryPage {
            next_cursor: Some("boundary".into()),
            ..stalled_page
        },
    );
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "boundary",
        WorkshopQueryPage {
            total: 5,
            next_cursor: Some("done".into()),
            outcomes: vec![WorkshopFetchOutcome::Found {
                item: sample_item(9706, "Inc Burst 3", 5_500, None),
            }
            .into()],
        },
    );
    state.sync.run_incremental_once().await.unwrap();
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(5_000)
    );
    state.sync.run_incremental_once().await.unwrap();
    assert!(state.repo.get_item(WorkshopId(9706)).unwrap().is_some());
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(6_000)
    );
}

#[tokio::test]
async fn incremental_scan_resumes_past_forty_pages_and_covers_checkpoint_ties() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state = ServerState::in_memory_with_upstream("admin-password", upstream.clone()).unwrap();
    state
        .config_store
        .update(|cfg| cfg.sync.incremental_pages_per_tick = 20)
        .unwrap();
    state
        .repo
        .set_sync_state("incremental_scan", r#"{"checkpoint":100}"#)
        .unwrap();

    for page in 1..=42 {
        let cursor = if page == 1 {
            "*".into()
        } else {
            page.to_string()
        };
        let updated = match page {
            41 => 100,
            42 => 99,
            _ => 400 - page as i64,
        };
        let item = sample_item(10_000 + page, "Burst update", updated, None);
        upstream.insert_query_page(
            QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
            MATCHING_FILE_TYPE_ITEMS,
            &cursor,
            WorkshopQueryPage {
                total: 43,
                next_cursor: Some((page + 1).to_string()),
                outcomes: vec![WorkshopFetchOutcome::Found { item }.into()],
            },
        );
    }
    for _ in 0..2 {
        assert_eq!(state.sync.run_incremental_once().await.unwrap(), 20);
        assert_eq!(
            state.sync.status().await.unwrap().high_water_time_updated,
            Some(100)
        );
    }
    assert_eq!(state.sync.run_incremental_once().await.unwrap(), 2);
    assert!(state.repo.get_item(WorkshopId(10_041)).unwrap().is_some());
    assert!(state.repo.get_item(WorkshopId(10_042)).unwrap().is_some());
    assert_eq!(
        state.sync.status().await.unwrap().high_water_time_updated,
        Some(399)
    );
}

#[tokio::test]
async fn unchanged_incremental_observation_outorders_an_older_restriction() {
    // Exercise both an all-unchanged page and one that already needs the writer.
    for mixed_page in [false, true] {
        let upstream = Arc::new(MockWorkshopUpstream::new());
        let state =
            ServerState::in_memory_with_upstream("admin-password", upstream.clone()).unwrap();
        let mut item = sample_item(9711, "Stable item", 200, None);
        state.repo.upsert_item(&item, false, true).unwrap();
        let wid = item.workshop_id;
        let older_observation = item.fetched_at + chrono::TimeDelta::seconds(1);
        item.fetched_at += chrono::TimeDelta::seconds(2);
        let latest_observation = item.fetched_at;
        let mut outcomes = vec![WorkshopFetchOutcome::Found { item }.into()];
        if mixed_page {
            outcomes.push(
                WorkshopFetchOutcome::Found {
                    item: sample_item(9712, "New item", 100, None),
                }
                .into(),
            );
        }
        upstream.insert_query_page(
            QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
            MATCHING_FILE_TYPE_ITEMS,
            "*",
            WorkshopQueryPage {
                total: outcomes.len() as u64,
                next_cursor: None,
                outcomes,
            },
        );
        state.sync.run_incremental_once().await.unwrap();

        let summary = state
            .repo
            .apply_upstream_outcomes(&[WorkshopFetchOutcome::PrivateOrUnavailable {
                workshop_id: wid,
                source: MetadataSource::SteamKit,
                observed_at: older_observation,
                reason: None,
            }
            .into()])
            .unwrap();
        assert_eq!(summary.skipped_stale, 1);
        let stored = state.repo.get_item(wid).unwrap().unwrap();
        assert_eq!(stored.record.status, WorkshopItemStatus::Active);
        assert_eq!(stored.last_verified_at, latest_observation);
        assert_eq!(stored.visibility_verified_at, latest_observation);
        assert_eq!(state.repo.list_revisions(wid).unwrap().len(), 1);
    }
}

#[tokio::test]
async fn cached_counts_covering_indexes_and_default_24h_recheck_ttl_avoid_table_scans() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("perf_check.db");
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let mut cfg = CatalogConfig::default();
    cfg.admin.password = "test-admin-password".into();
    cfg.sync.enable_incremental_sync = false;
    cfg.sync.enable_read_through = false;
    assert_eq!(cfg.sync.listing_recheck_ttl_secs, 86_400);

    let repo = Arc::new(ServerRepo::open(&db_path).unwrap());
    assert_eq!(repo.reader_pool_size(), 3);
    repo.with_transaction(|tx| {
        let synchronous: i64 = tx.pragma_query_value(None, "synchronous", |r| r.get(0))?;
        assert_eq!(
            synchronous, 2,
            "the writer must commit with synchronous=FULL"
        );
        Ok(())
    })
    .unwrap();
    let store = Arc::new(CatalogConfigStore::new(None, cfg));
    let state = ServerState::with_components(store, repo.clone(), upstream.clone());
    let app = build_router(state.clone());

    // Cold stats call populates O(1) CachedCounts.
    assert!(repo.try_cached_stats().is_none());
    assert_eq!(repo.stats().unwrap().total_items, 0);
    assert!(repo.try_cached_stats().is_some());

    // Populate diverse item states: recent indexed item (2h old < 24h default TTL),
    // collection, admin override, removed tombstone, private tombstone.
    let mut recent_item = sample_item(9801, "Recent Public Map", 1_000, None);
    recent_item.fetched_at -= chrono::Duration::hours(2);
    repo.upsert_item(&recent_item, false, true).unwrap();

    let mut collection = sample_item(9802, "Public Collection", 1_100, None);
    collection.file_type = WorkshopFileType::Collection;
    collection.fetched_at -= chrono::Duration::hours(2);
    repo.upsert_item(&collection, false, true).unwrap();

    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/admin/items/9803/override",
        vec![("X-Admin-Token", "test-admin-password")],
        Some(json!({ "status": "active", "title": "Admin Locked Item", "reason": "pin" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let mut to_remove = sample_item(9804, "Will Be Removed", 900, None);
    to_remove.status = WorkshopItemStatus::Removed;
    repo.upsert_item(&to_remove, false, true).unwrap();

    let mut to_private = sample_item(9805, "Workshop #9805", 800, None);
    to_private.status = WorkshopItemStatus::PrivateOrUnavailable;
    repo.upsert_item(&to_private, false, true).unwrap();

    // Cached stats stay warm in memory across writes and match fresh reopened SQLite counts.
    let mem_stats = repo
        .try_cached_stats()
        .expect("stats must stay warm via CountsDelta");
    assert_eq!(mem_stats.total_items, 5);
    assert_eq!(mem_stats.active_items, 3);
    assert_eq!(mem_stats.removed_items, 1);
    assert_eq!(mem_stats.private_items, 1);
    assert_eq!(mem_stats.collections_count, 1);
    assert_eq!(mem_stats.overridden_items, 1);
    assert_eq!(mem_stats.audit_logs_count, 1);

    // Clear override and verify CountsDelta updates overridden_items & audit_logs_count accurately.
    let (status, _) = json_request(
        &app,
        "DELETE",
        "/api/v1/admin/items/9803/override",
        vec![("X-Admin-Token", "test-admin-password")],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mem_stats_after_unlock = repo.try_cached_stats().unwrap();
    assert_eq!(mem_stats_after_unlock.overridden_items, 0);
    assert_eq!(mem_stats_after_unlock.audit_logs_count, 2);

    let fresh_reopened = ServerRepo::open(&db_path).unwrap();
    assert_eq!(mem_stats_after_unlock, fresh_reopened.stats().unwrap());
    drop(fresh_reopened);

    // Under default 24h `listing_recheck_ttl_secs`, 2-hour-old items must NOT be re-fetched.
    let _workers = state.sync.spawn_background_workers().drop_guard();
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    assert_eq!(upstream.fetch_count(WorkshopId(9801)), 0);
    assert_eq!(upstream.fetch_count(WorkshopId(9802)), 0);
    drop(_workers);

    // Verify SQLite EXPLAIN QUERY PLAN uses the partial covering index for `listing_recheck_ids`
    // and avoids temp B-tree sorts on public/admin updated browse queries.
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let explain = |sql: &str| -> String {
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        stmt.query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
            .join(" | ")
    };

    let recheck_plan = explain(
        "SELECT visibility_verified_epoch, workshop_id
         FROM workshop_items
         WHERE visibility_verified_epoch IS NOT NULL
           AND visibility_verified_epoch <= 1700000000
           AND (visibility_verified_epoch, workshop_id) > (-9223372036854775808, 0)
         ORDER BY visibility_verified_epoch ASC, workshop_id ASC
         LIMIT 50",
    );
    assert!(
        recheck_plan.contains("COVERING INDEX idx_workshop_items_listing_recheck_v1"),
        "listing_recheck_ids must use covering index without table lookup, got: {recheck_plan}"
    );

    let admin_updated_plan = explain(
        "SELECT w.workshop_id FROM workshop_items w
         ORDER BY COALESCE(w.time_updated, 0) DESC, w.workshop_id DESC
         LIMIT 30 OFFSET 0",
    );
    assert!(
        admin_updated_plan.contains("idx_workshop_items_admin_updated_v1")
            && !admin_updated_plan.contains("TEMP B-TREE"),
        "admin updated browse must use index without temp B-tree: {admin_updated_plan}"
    );

    conn.execute_batch(
        "WITH RECURSIVE ids(id) AS (VALUES(20000) UNION ALL SELECT id + 1 FROM ids WHERE id < 29999)
         INSERT INTO workshop_items (
             workshop_id, file_type, status, title, source, fetched_at, last_verified_at,
             time_created, time_updated, catalog_indexed, is_listed
         )
         SELECT id, 'item', 'active', 'Read-through only', 'steam_kit',
                datetime('now'), datetime('now'), 2000000000, 2000000000, 0, 1
         FROM ids;",
    ).unwrap();
    for (column, index) in [
        ("time_updated", "idx_workshop_items_listed_updated_v2"),
        ("time_created", "idx_workshop_items_listed_newest_v2"),
    ] {
        let sql = format!(
            "SELECT w.workshop_id, w.title FROM workshop_items w
             WHERE w.catalog_indexed = 1 AND w.is_listed = 1 AND w.file_type = 'item'
             ORDER BY COALESCE(w.{column}, 0) DESC, w.workshop_id DESC
             LIMIT 30 OFFSET 0",
        );
        let plan = explain(&sql);
        assert!(
            plan.contains(index) && !plan.contains("TEMP B-TREE"),
            "{plan}"
        );
        let mut stmt = conn.prepare(&sql).unwrap();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            assert!(row.get::<_, i64>(0).unwrap() < 20_000);
        }
        drop(rows);
        let steps = stmt.get_status(rusqlite::StatementStatus::VmStep);
        assert!(
            steps < 1_000,
            "public browse used {steps} steps for {column}"
        );
    }
}

#[test]
fn external_writes_invalidate_cached_counts_and_browse_totals() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let repo = ServerRepo::open(&path).unwrap();
    let other = ServerRepo::open(&path).unwrap();
    repo.upsert_item(&sample_item(9901, "First item", 100, None), false, true)
        .unwrap();
    assert_eq!(repo.stats().unwrap().total_items, 1);

    other
        .upsert_item(&sample_item(9902, "Second item", 200, None), false, true)
        .unwrap();
    assert!(repo.try_cached_stats().is_none());
    let page = repo
        .search(
            &SearchQuery {
                page: 2,
                page_size: 1,
                file_type: Some(WorkshopFileType::Item),
                ..Default::default()
            },
            true,
        )
        .unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.items.len(), 1);
    assert_eq!(repo.stats().unwrap().total_items, 2);

    repo.upsert_item(&sample_item(9903, "Third item", 300, None), false, true)
        .unwrap();
    assert_eq!(repo.try_cached_stats().unwrap().total_items, 3);
}

#[tokio::test]
async fn external_writes_invalidate_cached_sync_status() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let state = ServerState::with_components(
        Arc::new(CatalogConfigStore::new(None, CatalogConfig::default())),
        Arc::new(ServerRepo::open(&path).unwrap()),
        Arc::new(MockWorkshopUpstream::new()),
    );
    let initial = state.sync.status().await.unwrap();
    assert_eq!(initial.high_water_time_updated, None);
    assert_eq!(initial.backfill_synced_total, 0);

    let mut other = rusqlite::Connection::open(&path).unwrap();
    let write = other.transaction().unwrap();
    for (key, value) in [
        ("incremental_scan", r#"{"checkpoint":100}"#),
        ("backfill_cursor", "next"),
        ("backfill_synced_total", "42"),
        ("remote_workshop_total", "50"),
    ] {
        write
            .execute(
                "INSERT INTO sync_state (key, value) VALUES (?1, ?2)",
                [key, value],
            )
            .unwrap();
    }
    write.commit().unwrap();

    let updated = state.sync.status().await.unwrap();
    assert_eq!(updated.high_water_time_updated, Some(100));
    assert_eq!(updated.backfill_cursor.as_deref(), Some("next"));
    assert_eq!(updated.backfill_synced_total, 42);
    assert_eq!(updated.remote_workshop_total, Some(50));
    assert_eq!(state.sync.status().await.unwrap(), updated);
}

#[test]
fn concurrent_readers_keep_cached_counts_warm_and_external_write_before_local_write_invalidates_delta(
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let repo = Arc::new(ServerRepo::open(&path).unwrap());
    let other = ServerRepo::open(&path).unwrap();

    repo.upsert_item(&sample_item(9911, "First item", 100, None), false, true)
        .unwrap();
    assert_eq!(repo.stats().unwrap().total_items, 1);

    // 1. Concurrent reader threads must serialize `PRAGMA data_version` probes cleanly
    //    without colliding on `writer.try_lock()` and causing spurious `None` cache misses.
    std::thread::scope(|scope| {
        for _ in 0..6 {
            let repo = Arc::clone(&repo);
            scope.spawn(move || {
                for _ in 0..40 {
                    assert_eq!(
                        repo.try_cached_stats()
                            .expect("concurrent readers must not knock out cached_counts")
                            .total_items,
                        1
                    );
                }
            });
        }
    });

    // 2. External commit followed immediately by a local write (with NO `stats()` read in between)
    //    must detect the external `data_version` advance before `BEGIN IMMEDIATE` and invalidate
    //    `cached_counts` instead of applying `+1` onto the stale count of `1`.
    other
        .upsert_item(
            &sample_item(9912, "External second item", 200, None),
            false,
            true,
        )
        .unwrap();
    repo.upsert_item(
        &sample_item(9913, "Local third item", 300, None),
        false,
        true,
    )
    .unwrap();

    assert!(
        repo.try_cached_stats().is_none(),
        "local write after external commit must invalidate stale cached_counts"
    );
    assert_eq!(repo.stats().unwrap().total_items, 3);
    assert_eq!(repo.try_cached_stats().unwrap().total_items, 3);
}

#[tokio::test]
async fn stale_public_feed_on_unlisted_cache_and_overridden_negative_markers_leave_writer_idle() {
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let state =
        ServerState::in_memory_with_upstream("test-admin-password", upstream.clone()).unwrap();
    let app = build_router(state.clone());

    // 1. Cache a newer unlisted revision (time_updated = 500) via Read-Through (`CacheOnly`).
    let mut newer_unlisted = sample_item(9950, "Author Unlisted v2", 500, None);
    let initial_time = newer_unlisted.fetched_at;
    upstream.insert_outcome(
        WorkshopId(9950),
        WorkshopObservation {
            outcome: WorkshopFetchOutcome::Found {
                item: newer_unlisted.clone(),
            },
            listed: false,
            consumer_appid: Some(550),
        },
    );
    let (status, _) = json_request(&app, "GET", "/api/v1/items/9950", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        state
            .repo
            .get_item(WorkshopId(9950))
            .unwrap()
            .unwrap()
            .is_listed,
        Some(false)
    );

    // 2. Record a `negative_cache` marker for unknown item #9951, then lock an admin override on #9951.
    upstream.insert_outcome(
        WorkshopId(9951),
        WorkshopFetchOutcome::PrivateOrUnavailable {
            workshop_id: WorkshopId(9951),
            source: MetadataSource::SteamKit,
            observed_at: initial_time,
            reason: Some("restricted".into()),
        },
    );
    let (status, _) = json_request(&app, "GET", "/api/v1/items/9951", vec![], None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = json_request(
        &app,
        "POST",
        "/api/v1/admin/items/9951/override",
        vec![("X-Admin-Token", "test-admin-password")],
        Some(json!({ "status": "active", "title": "Pinned Item", "reason": "rescue" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 3. Seed incremental feed past checkpoint with:
    //    - #9950 at an OLDER Steam version (time_updated = 400 < 500) but NEWER `observed_at` and `listed = true`,
    //    - #9951 (overridden, formerly in `negative_cache`).
    state
        .repo
        .set_sync_state("incremental_scan", r#"{"checkpoint":450,"pending":null}"#)
        .unwrap();
    newer_unlisted.time_updated = Some(400);
    newer_unlisted.fetched_at = initial_time + chrono::TimeDelta::seconds(30);
    let mut feed_9951 = sample_item(9951, "Upstream Pinned", 350, None);
    feed_9951.fetched_at = initial_time + chrono::TimeDelta::seconds(30);
    upstream.insert_query_page(
        QUERY_TYPE_RANKED_BY_LAST_UPDATED_DATE,
        MATCHING_FILE_TYPE_ITEMS,
        "*",
        WorkshopQueryPage {
            total: 0,
            next_cursor: None,
            outcomes: vec![
                WorkshopFetchOutcome::Found {
                    item: newer_unlisted,
                }
                .into(),
                WorkshopFetchOutcome::Found { item: feed_9951 }.into(),
            ],
        },
    );

    let seq_before = state.repo.write_seq();
    let upserted = state.sync.run_incremental_once().await.unwrap();
    assert_eq!(upserted, 0);
    assert_eq!(
        state.repo.write_seq(),
        seq_before,
        "stale public feed on unlisted cache and overridden former-negative item must skip SQLite writer"
    );
    let stored_9950 = state.repo.get_item(WorkshopId(9950)).unwrap().unwrap();
    assert_eq!(stored_9950.is_listed, Some(false));

    // 4. Unlock #9951 (`source = 'catalog_server'`) and refresh with identical upstream metadata:
    //    `source` must transition back to `SteamKit`.
    let mut identical_upstream = sample_item(9951, "Pinned Item", 0, None);
    identical_upstream.time_updated = state
        .repo
        .get_item(WorkshopId(9951))
        .unwrap()
        .unwrap()
        .record
        .time_updated;
    identical_upstream.fetched_at = Utc::now() + chrono::TimeDelta::seconds(5);
    upstream.insert_outcome(
        WorkshopId(9951),
        WorkshopFetchOutcome::Found {
            item: identical_upstream,
        },
    );
    let (status, _) = json_request(
        &app,
        "DELETE",
        "/api/v1/admin/items/9951/override",
        vec![("X-Admin-Token", "test-admin-password")],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        state
            .repo
            .get_item(WorkshopId(9951))
            .unwrap()
            .unwrap()
            .record
            .source,
        MetadataSource::SteamKit
    );
}

#[test]
fn stats_and_admin_browse_use_covering_indexes_and_v3_to_v4_skips_full_table_rewrite() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("covering_counts.db");
    let repo = ServerRepo::open(&db_path).unwrap();

    let mut active_item = sample_item(10_001, "Active Map", 1_000, None);
    active_item.subscriptions = Some(2_500);
    repo.upsert_item(&active_item, false, true).unwrap();

    let mut collection = sample_item(10_002, "Active Collection", 1_100, None);
    collection.file_type = WorkshopFileType::Collection;
    repo.upsert_item(&collection, false, true).unwrap();

    let mut overridden = sample_item(10_003, "Pinned Override", 1_200, None);
    overridden.source = MetadataSource::AdminOverride;
    repo.upsert_item(&overridden, true, true).unwrap();

    let mut removed = sample_item(10_004, "Removed Addon", 900, None);
    removed.status = WorkshopItemStatus::Removed;
    repo.upsert_item(&removed, false, true).unwrap();

    let stats = repo.stats().unwrap();
    assert_eq!(stats.total_items, 4);
    assert_eq!(stats.active_items, 3);
    assert_eq!(stats.removed_items, 1);
    assert_eq!(stats.collections_count, 1);
    assert_eq!(stats.overridden_items, 1);
    drop(repo);

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let explain = |sql: &str| -> String {
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        stmt.query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
            .join(" | ")
    };

    let group_plan = explain(
        "SELECT status, file_type, catalog_indexed, is_listed, COUNT(*)
         FROM workshop_items
         GROUP BY status, file_type, catalog_indexed, is_listed",
    );
    assert!(
        group_plan.contains("COVERING INDEX idx_workshop_items_counts_v1")
            && !group_plan.contains("TEMP B-TREE"),
        "stats bucket query must use covering index without table scan or temp B-tree: {group_plan}"
    );

    let override_plan = explain("SELECT COUNT(*) FROM workshop_items WHERE is_admin_override = 1");
    assert!(
        override_plan.contains("COVERING INDEX idx_workshop_items_admin_override_v1"),
        "overridden_items count must use partial covering index: {override_plan}"
    );

    let admin_subs_plan = explain(
        "SELECT w.workshop_id FROM workshop_items w
         ORDER BY COALESCE(w.subscriptions, 0) DESC, w.workshop_id ASC
         LIMIT 30 OFFSET 0",
    );
    assert!(
        admin_subs_plan.contains("idx_workshop_items_admin_subs_v1")
            && !admin_subs_plan.contains("TEMP B-TREE"),
        "admin subscriptions browse must use expression index without temp B-tree: {admin_subs_plan}"
    );

    // Simulate an already-migrated v3 database upgrading to v4: reopening must advance
    // `data_migration_version` to "4" without re-running full-table row updates.
    conn.execute(
        "UPDATE sync_state SET value = '3' WHERE key = 'data_migration_version'",
        [],
    )
    .unwrap();
    drop(conn);

    let reopened = ServerRepo::open(&db_path).unwrap();
    assert_eq!(
        reopened
            .get_sync_state("data_migration_version")
            .unwrap()
            .as_deref(),
        Some("4")
    );
    assert_eq!(reopened.stats().unwrap(), stats);
}

#[tokio::test]
async fn bootstrap_router_serves_admin_console_and_preserves_session_across_db_ready() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("bootstrap_ready.db");

    let config_path = dir.path().join("catalog.toml");
    let (mut cfg, generated) = CatalogConfig::load_or_init(&config_path).unwrap();
    assert!(generated);
    cfg.admin.allow_insecure_http = true;
    let initial_username = cfg.admin.username.clone();
    let initial_password = cfg.admin.password.clone();
    let session_ttl_hours = cfg.admin.session_ttl_hours;
    let store = Arc::new(CatalogConfigStore::new(Some(config_path), cfg));
    let auth = Arc::new(l4a_server::auth::AdminAuthManager::new(
        initial_username.clone(),
        initial_password.clone(),
        session_ttl_hours,
    ));

    let (app, handle) =
        l4a_server::build_bootstrap_router(store.clone(), auth.clone(), "正在建立全文索引 (1/4)…");

    // 1. `/admin/` static console HTML and `/api/v1/health` respond immediately while DB is migrating.
    let (status, _, html_bytes) = raw_request(&app, "GET", "/admin/", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!html_bytes.is_empty());

    let (status, health_bytes) = json_request(&app, "GET", "/api/v1/health", vec![], None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let health_json: serde_json::Value = serde_json::from_slice(&health_bytes).unwrap();
    assert_eq!(health_json["status"], "starting");
    assert_eq!(health_json["phase"], "正在建立全文索引 (1/4)…");

    // 2. Admin can log in during startup migration and observe live migration progress via `/overview`.
    let (status, login_headers, login_bytes) = raw_request(
        &app,
        "POST",
        "/api/v1/admin/auth/login",
        vec![],
        Some(json!({ "username": initial_username, "password": initial_password })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let login_resp: AdminLoginResponse = serde_json::from_slice(&login_bytes).unwrap();
    assert_eq!(login_resp.username, initial_username);
    let cookie = login_headers
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let (status, me_bytes) = json_request(
        &app,
        "GET",
        "/api/v1/admin/auth/me",
        vec![("Cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let me: AdminSessionInfo = serde_json::from_slice(&me_bytes).unwrap();
    assert!(me.authenticated);

    handle.progress().set("正在预热目录统计缓存…");
    let (status, overview_starting_bytes) = json_request(
        &app,
        "GET",
        "/api/v1/admin/overview",
        vec![("Cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let starting_json: serde_json::Value =
        serde_json::from_slice(&overview_starting_bytes).unwrap();
    assert_eq!(starting_json["starting"], true);
    assert!(starting_json["error"]
        .as_str()
        .unwrap_or_default()
        .contains("正在预热目录统计缓存…"));

    // 3. Once DB finishes opening and `mark_ready` is called, the existing cookie works seamlessly.
    let repo = Arc::new(
        ServerRepo::open_with_pool_size_and_progress(&db_path, 2, Some(handle.progress())).unwrap(),
    );
    repo.upsert_item(&sample_item(10_101, "Ready Map", 500, None), false, true)
        .unwrap();
    let _ = repo.stats().unwrap();
    let state = ServerState::with_components_and_auth(
        store,
        repo,
        auth,
        Arc::new(MockWorkshopUpstream::new()),
    );
    handle.mark_ready(state);

    // The explicit index path exercises the asset wildcard even without a frontend build.
    let (status, _, body) = raw_request(&app, "GET", "/admin/index.html", vec![], None).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(body, html_bytes);

    let (status, _, _) = raw_request(&app, "GET", "/admin/assets/missing.js", vec![], None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, overview_ready_bytes) = json_request(
        &app,
        "GET",
        "/api/v1/admin/overview",
        vec![("Cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let overview: CatalogOverviewResponse = serde_json::from_slice(&overview_ready_bytes).unwrap();
    assert_eq!(overview.stats.total_items, 1);

    let (status, health_ready_bytes) =
        json_request(&app, "GET", "/api/v1/health", vec![], None).await;
    assert_eq!(status, StatusCode::OK);
    let health_ready: serde_json::Value = serde_json::from_slice(&health_ready_bytes).unwrap();
    assert_eq!(health_ready["items"], 1);
}

#[tokio::test]
async fn admin_overview_and_search_bypass_saturated_public_reader_pool() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("isolated_admin_reader.db");

    let mut cfg = CatalogConfig::default();
    cfg.admin.password = "test-admin-password".into();
    cfg.server.db_read_pool_size = 1;
    let store = Arc::new(CatalogConfigStore::new(None, cfg));

    let repo = Arc::new(ServerRepo::open_with_pool_size(&db_path, 1).unwrap());
    repo.upsert_item(
        &sample_item(10_201, "Isolated Admin Item", 1_000, None),
        false,
        true,
    )
    .unwrap();
    let state = ServerState::with_components(
        store,
        Arc::clone(&repo),
        Arc::new(MockWorkshopUpstream::new()),
    );
    let app = build_router(state.clone());

    // Occupy the ONLY public reader slot (`pool_size = 1`).
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let repo_for_public = Arc::clone(&repo);
    let blocked_public_read = tokio::spawn(async move {
        repo_for_public
            .read_async(move |r| {
                let _ = r.get_item(WorkshopId(10_201))?;
                let _ = entered_tx.send(());
                let _ = release_rx.blocking_recv();
                Ok(())
            })
            .await
    });
    entered_rx.await.unwrap();

    // Even with the public reader pool 100% saturated,
    // `/api/v1/admin/overview` and `/api/v1/admin/items/search` must respond promptly.
    let (overview_status, overview_bytes) = tokio::time::timeout(
        std::time::Duration::from_millis(2500),
        json_request(
            &app,
            "GET",
            "/api/v1/admin/overview",
            vec![("X-Admin-Token", "test-admin-password")],
            None,
        ),
    )
    .await
    .expect("admin_overview must not block on public reader pool");
    assert_eq!(overview_status, StatusCode::OK);
    let overview: CatalogOverviewResponse = serde_json::from_slice(&overview_bytes).unwrap();
    assert_eq!(overview.stats.total_items, 1);

    let (search_status, search_bytes) = tokio::time::timeout(
        std::time::Duration::from_millis(2500),
        json_request(
            &app,
            "GET",
            "/api/v1/admin/items/search?q=Isolated",
            vec![("X-Admin-Token", "test-admin-password")],
            None,
        ),
    )
    .await
    .expect("admin_search_items must not starve behind public reader pool");
    assert_eq!(search_status, StatusCode::OK);
    let search_resp: SearchResponse = serde_json::from_slice(&search_bytes).unwrap();
    assert_eq!(search_resp.total, 1);

    let _ = release_tx.send(());
    blocked_public_read.await.unwrap().unwrap();
}
