mod common;

use common::{
    catalog_app, encode_q, item_with, sample_item,
    search::{assert_cat, assert_q, search_result_ids},
    steam_app,
};
use l4a_protocol::{MetadataSource, WorkshopFileType, WorkshopId, WorkshopItemRecord};

#[tokio::test]
async fn search_items_supports_catalog_sorts_and_title_relevance() {
    let (state, _, app) = catalog_app();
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
        let item = WorkshopItemRecord {
            description: description.map(str::to_owned),
            creator_steam_id: None,
            creator_name: None,
            preview_url: None,
            previews: vec![],
            file_size: None,
            time_created: created,
            time_updated: updated,
            tags: vec!["Campaign".into()],
            subscriptions,
            favorites: None,
            source: MetadataSource::AdminOverride,
            ..sample_item(id, title, 0, None)
        };
        state.repo.upsert_item(&item, true, false).unwrap();
    }

    for (params, expected) in [
        (
            "sort=updated_asc",
            [9006, 9003, 9001, 9002, 9004, 9007, 9005],
        ),
        ("sort=title", [9004, 9005, 9006, 9001, 9003, 9002, 9007]),
        (
            "sort=subscriptions",
            [9004, 9005, 9006, 9002, 9003, 9007, 9001],
        ),
        ("sort=newest", [9007, 9003, 9002, 9006, 9004, 9001, 9005]),
        ("sort=updated", [9005, 9007, 9004, 9002, 9001, 9003, 9006]),
        ("", [9005, 9004, 9006, 9002, 9003, 9007, 9001]),
    ] {
        assert_cat(&app, params, &expected).await;
    }
    for params in ["q=%20MiSSIon_%20", "q=mission_&sort=relevance"] {
        assert_cat(&app, params, &[9001, 9002, 9003, 9004]).await;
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
            let params = format!("q=mission_&sort={sort}&page={page}&pageSize=2");
            assert_eq!(
                search_result_ids(&app, &params).await,
                (4, items.to_vec()),
                "{params}"
            );
        }
    }
    assert_cat(&app, "q=in%20the%20description", &[9005, 9006]).await;
}

#[tokio::test]
async fn search_keeps_camel_case_aliases_and_validates_polyphonic_readings() {
    let (state, _, app) = catalog_app();
    for (id, title, description) in [
        (41, "[L4D2] Left4Dead2Remastered", None),
        (42, "Fixture A", Some("[b]DayBreak[/b]")),
        (43, "Fixture B", Some("NightOfTheLivingDead2Remastered")),
        (44, "银行行长", None),
        (45, "银行转账", None),
        (46, "银行 行长", None),
    ] {
        state
            .repo
            .upsert_item(
                &item_with(id, title, |i| {
                    i.description = description.map(str::to_owned)
                }),
                false,
                false,
            )
            .unwrap();
    }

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
        assert_cat(&app, &format!("q={query}"), &[id]).await;
    }
}

#[tokio::test]
async fn description_fallback_checks_only_visible_text() {
    let (state, _, app) = catalog_app();
    for (id, title, description) in [
        (41, "Fixture A", Some("[img]HtTpS://example.test/mixedcasefilename.png\n[b]Still visible[/b] mission [url=https://example.test/mission_backup?x=%21]Read more[/url] Steam://url/CommunityFilePage/123456")),
        (42, "Fixture B", Some("Visible mission_ text, 80％ complete")),
        (43, "Download 100％", None),
    ] {
        let rec = item_with(id, title, |i| {
            i.description = description.map(str::to_owned);
            if id == 42 {
                i.tags.push("Description only".into());
            }
        });
        state.repo.upsert_item(&rec, false, false).unwrap();
    }
    for (params, expected) in [
        ("q=still+visible", &[41][..]),
        ("q=read+more", &[41]),
        ("q=mission_", &[42]),
        ("q=_", &[42]),
        ("q=mixedcasefilename", &[]),
        ("q=123456", &[]),
        ("q=%25", &[43]),
        ("q=%EF%BC%85", &[43]),
        ("q=%EF%BC%85&tag=DESCRIPTION+ONLY", &[42]),
    ] {
        assert_cat(&app, params, expected).await;
    }
}

#[tokio::test]
async fn workshop_links_are_exact_and_numeric_search_merges_distinct_candidates() {
    let (state, _, app) = catalog_app();
    for (id, title) in [(42, "Fixture 42"), (421, "Fixture A"), (88, "Another 42")] {
        state
            .repo
            .upsert_item(
                &item_with(id, title, |i| i.description = None),
                false,
                false,
            )
            .unwrap();
    }

    for link in [
        "steam://url/CommunityFilePage/42",
        "https://steamcommunity.com/sharedfiles/filedetails/?searchtext=fixture&id=42",
        "https://steamcommunity.com/workshop/filedetails/?id=42",
    ] {
        let params = encode_q(link);
        assert_cat(&app, &params, &[42]).await;
        assert_eq!(
            search_result_ids(&app, &format!("{params}&page=2")).await,
            (1, vec![])
        );
        assert_cat(&app, &format!("{params}&tag=Missing"), &[]).await;
    }
    for invalid in [
        "https://steamcommunity.com/groups/example?id=42",
        "https://example.test/steamcommunity.com/sharedfiles/filedetails/?id=42",
        "https://steamcommunity.com/sharedfiles/filedetails/?id=42extra",
    ] {
        assert_cat(&app, &encode_q(invalid), &[]).await;
    }
    assert_cat(&app, "q=42", &[42, 88, 421]).await;
    assert_cat(&app, "q=%2300042", &[42]).await;
}

#[tokio::test]
async fn search_handles_spaceless_compounds_pinyin_and_avoids_description_noise() {
    let (state, _, app) = catalog_app();
    let insert = |id: u64,
                  title: &str,
                  creator: Option<&str>,
                  desc: Option<&str>,
                  tags: &[&str],
                  subs: u64| {
        let rec = item_with(id, title, |i| {
            i.time_updated = Some(1_700_000_000 + id as i64);
            i.creator_name = creator.map(str::to_owned);
            i.description = desc.map(str::to_owned);
            i.tags = tags.iter().map(|t| (*t).to_string()).collect();
            i.subscriptions = Some(subs);
        });
        state.repo.upsert_item(&rec, false, false).unwrap();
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
    insert(3087112386, "【Punishing: Gray Raven】曲·启明·泛用式替换Nick", Some("热油糕手"), Some("本模型素材的最终版权归【广州库洛科技有限公司】所有\nThe final copyright of this model material belongs to Guangzhou Kuluo Technology Co., Ltd"), &["Survivors", "Nick"], 3_168);
    insert(
        3115675033,
        "NanningCity V1.16.1",
        Some("HerobrineAce"),
        Some("南宁市战役地图"),
        &["Campaigns", "Co-op"],
        544_522,
    );

    for q in ["q=DayBreak", "q=daybreak", "q=Day%20Break", "q=day_break"] {
        assert_cat(&app, q, &[2750097524]).await;
    }
    let expected_early: Vec<u64> = (1..=6).map(|p| 3560883920 + p).collect();
    for q in ["q=EarlyDays", "q=earlydays", "q=Early%20Days"] {
        assert_cat(&app, q, &expected_early).await;
    }
    for q in [
        "q=zengcheng",
        "q=%E5%A2%9E%E5%9F%8E",
        "q=%E5%B9%BF%E5%B7%9E",
        "q=guangzhou",
        "q=guang%20zhou",
        "q=guangzhouzengcheng",
    ] {
        assert_cat(&app, q, &[2396847377]).await;
    }
    for (params, expected) in [
        ("q=%E5%B9%BF%E5%B7%9E&tag=Survivors", &[3087112386][..]),
        ("q=yichang", &[3578078027, 2802325803]),
        ("q=zc1_m1", &[2396847377]),
        ("q=Liwan%20District", &[3756711360]),
        ("q=%E5%8D%97%E5%AE%81", &[3115675033]),
        ("q=%E5%BA%93%E6%B4%9B", &[3087112386]),
        ("q=%E9%95%BF%E8%BF%9C%E7%9A%84%E6%A2%A6", &[2396847377]),
        (
            "q=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D2396847377",
            &[2396847377],
        ),
    ] {
        assert_cat(&app, params, expected).await;
    }
}

#[tokio::test]
async fn bare_collection_id_stays_searchable_after_indexing_and_title_only_numeric_skips_id_injection(
) {
    let (state, upstream, app) = steam_app();
    common::seed_items(
        &state.repo,
        &[
            item_with(349900, "Indexed Friday Collection", |i| {
                i.time_updated = Some(300);
                i.file_type = WorkshopFileType::Collection;
            }),
            item_with(3499001, "Prefix Item", |i| i.time_updated = Some(200)),
            item_with(3499002, "Prefix Collection Excluded", |i| {
                i.time_updated = Some(250);
                i.file_type = WorkshopFileType::Collection;
            }),
            item_with(610701, "Campaign 610700 Redux", |i| {
                i.time_updated = Some(410)
            }),
        ],
    );
    upstream.insert_item(sample_item(610700, "Silent Forest", 400, None));

    for (params, expected) in [
        ("q=349900", &[349900][..]),
        ("q=349900&source=catalog", &[349900, 3499001]),
        ("q=349900&sort=title", &[349900, 3499001]),
        ("q=349900&fileType=item&source=catalog", &[3499001]),
        ("q=349900&fileType=item", &[]),
        ("q=349900&tag=Survivors", &[]),
        ("q=610700&searchTarget=title&source=catalog", &[610701]),
        ("q=610700&searchTarget=title&sort=title", &[610701]),
    ] {
        assert_cat(&app, params, expected).await;
    }
    assert_eq!(upstream.fetch_count(WorkshopId(610700)), 0);

    assert_cat(&app, "q=https%3A%2F%2Fsteamcommunity.com%2Fsharedfiles%2Ffiledetails%2F%3Fid%3D610700&searchTarget=title", &[610700]).await;
    assert_eq!(upstream.fetch_count(WorkshopId(610700)), 1);
}

#[tokio::test]
async fn search_preserves_terms_beyond_sixteen_across_catalog_and_fallback() {
    let (state, upstream, app) = steam_app();
    let words: Vec<String> = (1..=19).map(|i| format!("term{i:02}")).collect();
    let partial_16 = words[..16].join(" ");
    let mut all_20_words = words;
    all_20_words.push("finalkeyword".to_string());
    let full_20 = all_20_words.join(" ");

    common::seed_items(
        &state.repo,
        &[
            item_with(9951, &partial_16, |i| {
                i.description = Some(partial_16.clone())
            }),
            item_with(9952, &full_20, |i| {
                i.time_updated = Some(200);
                i.description = None;
            }),
        ],
    );

    let encoded_q = encode_q(&full_20);
    assert_cat(&app, &format!("{encoded_q}&source=catalog"), &[9952]).await;

    upstream.set_fail_searches(true);
    assert_q(
        &app,
        &format!("{encoded_q}&language=zh-CN"),
        "catalog-fallback",
        1,
        &[9952],
    )
    .await;
}
