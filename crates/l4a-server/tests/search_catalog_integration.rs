mod common;

use axum::http::StatusCode;
use chrono::Utc;
use common::{
    catalog_default_state, json_request, sample_item,
    search::{search_result_ids, search_with_mode},
};
use l4a_protocol::{
    MetadataSource, SearchResponse, WorkshopFileType, WorkshopId, WorkshopItemRecord,
    WorkshopItemStatus,
};
use l4a_server::{build_router, upstream::MockWorkshopUpstream, ServerState};
use std::sync::Arc;

#[tokio::test]
async fn search_items_supports_catalog_sorts_and_title_relevance() {
    let state = catalog_default_state(ServerState::in_memory("test-admin-password").unwrap());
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
    let state = catalog_default_state(ServerState::in_memory("test-admin-password").unwrap());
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
    let state = catalog_default_state(ServerState::in_memory("test-admin-password").unwrap());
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
    let state = catalog_default_state(ServerState::in_memory("test-admin-password").unwrap());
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

#[tokio::test]
async fn search_handles_spaceless_compounds_pinyin_and_avoids_description_noise() {
    let state = catalog_default_state(ServerState::in_memory("test-admin-password").unwrap());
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

    // 1. Bare 6+ digit collection ID matches after indexing in Steam (exact hit) and Catalog (exact + prefix item),
    //    without widening numeric prefix search to prefix_col (3499002).
    assert_eq!(search_result_ids(&app, "q=349900").await, (1, vec![349900]));
    assert_eq!(
        search_result_ids(&app, "q=349900&source=catalog").await,
        (2, vec![349900, 3499001])
    );
    assert_eq!(
        search_result_ids(&app, "q=349900&sort=title").await,
        (2, vec![349900, 3499001])
    );
    // Explicit fileType=item still excludes the collection!
    assert_eq!(
        search_result_ids(&app, "q=349900&fileType=item&source=catalog").await,
        (1, vec![3499001])
    );
    assert_eq!(
        search_result_ids(&app, "q=349900&fileType=item").await,
        (0, vec![])
    );
    // Explicit tag mismatch still excludes the collection!
    assert_eq!(
        search_result_ids(&app, "q=349900&tag=Survivors").await,
        (0, vec![])
    );

    // 2. searchTarget=title skips bare-ID GetDetails injection while matching titles with the number in Catalog.
    assert_eq!(
        search_result_ids(&app, "q=610700&searchTarget=title&source=catalog").await,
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
async fn search_preserves_terms_beyond_sixteen_across_catalog_and_fallback() {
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

    // Explicit catalog search excludes 9951 and keeps 9952.
    assert_eq!(
        search_result_ids(&app, &format!("{encoded_q}&source=catalog")).await,
        (1, vec![9952])
    );

    // Local fallback when Steam fails also excludes 9951 and keeps 9952.
    upstream.set_fail_searches(true);
    let (_, mode, fb_resp) = search_with_mode(
        &app,
        &format!("/api/v1/items/search?{encoded_q}&language=zh-CN"),
        vec![],
    )
    .await;
    assert_eq!(mode.as_deref(), Some("catalog-fallback"));
    assert_eq!(
        fb_resp
            .items
            .iter()
            .map(|i| i.workshop_id.0)
            .collect::<Vec<_>>(),
        vec![9952]
    );
}
