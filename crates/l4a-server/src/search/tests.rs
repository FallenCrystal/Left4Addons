use super::pinyin::pinyin_fts_clause;
use super::query::fts_quote;
use super::*;

#[test]
fn compact_and_camel_case_matching_finds_daybreak_and_earlydays() {
    let day_break_doc = build_indexed_document("Day Break v2", Some("Hoangzp"), None);
    assert!(day_break_doc.title_compact.contains("daybreak"));

    for query_str in ["DayBreak", "daybreak", "Day Break", "day_break", "daybre"] {
        let q = parse_query(query_str).unwrap();
        let rank = score_primary_candidate(&q, 2750097524, "Day Break v2", Some("Hoangzp"));
        assert!(
            rank.is_some_and(|r| r.tier <= 1),
            "expected top tier for {query_str}, got {rank:?}"
        );
    }

    let q = parse_query("daybreak").unwrap();
    assert!(score_primary_candidate(&q, 1, "Friday Breaking", None).is_none());

    let q = parse_query("EarlyDays").unwrap();
    for part in 1..=6 {
        let title = format!("Early Days PART {part}/6");
        assert_eq!(
            score_primary_candidate(&q, 100 + part, &title, Some("perfect_buddy")),
            Some(MatchRank {
                tier: 1,
                sub_rank: 1
            })
        );
    }
}

#[test]
fn chinese_pinyin_matches_guangzhou_and_yichang_without_english_false_positives() {
    let gz_title = "广州增城 （Zengcheng）Lv8.06";
    let gz_doc = build_indexed_document(gz_title, Some("长远的梦"), None);
    for prefix in ["guangzho", "zengchen"] {
        assert!(gz_doc
            .title_pinyin
            .split_whitespace()
            .any(|key| key == prefix));
    }

    for q_str in [
        "guangzhou",
        "guang zhou",
        "guangzhouzengcheng",
        "广州",
        "增城",
        "zengcheng",
    ] {
        let q = parse_query(q_str).unwrap();
        assert!(
            score_primary_candidate(&q, 2396847377, gz_title, Some("长远的梦")).is_some(),
            "expected {q_str} to match {gz_title}"
        );
    }

    let yc_q = parse_query("yichang").unwrap();
    assert_eq!(
        score_primary_candidate(&yc_q, 2802325803, "宜昌市V5.01", Some("JohNny.R")),
        Some(MatchRank {
            tier: 4,
            sub_rank: 0
        })
    );

    for (q_str, title) in [
        ("chongqing", "重庆洪崖洞"),
        ("xiamen", "厦门鼓浪屿"),
        ("chengdu", "成都春熙路"),
        ("nvwu", "月光女巫替换"),
        ("yinhanghangzhang", "银行行长"),
    ] {
        let q = parse_query(q_str).unwrap();
        let doc = build_indexed_document(title, None, None);
        let clause = pinyin_fts_clause(q_str).unwrap();
        assert!(
            doc.title_pinyin
                .split_whitespace()
                .any(|key| clause.contains(&fts_quote(key))),
            "expected pinyin candidate for {q_str} in {title}: {}",
            doc.title_pinyin
        );
        assert!(score_primary_candidate(&q, 1, title, None).is_some());
    }

    for (q_str, title) in [("man", "满血复活"), ("gun", "铁棍武器"), ("die", "蝴蝶刀")] {
        let q = parse_query(q_str).unwrap();
        assert!(
            score_primary_candidate(&q, 1, title, None).is_none(),
            "{q_str} should not false-match {title}"
        );
    }
}

#[test]
fn literal_underscore_suffix_rejects_non_matching_word() {
    let q = parse_query("mission_").unwrap();
    for (id, title, expected) in [
        (9001, "MISSION_", true),
        (9002, "mission_ Zulu", true),
        (9004, "An earlier Mission_ text", true),
        (9007, "MissionX", false),
    ] {
        assert_eq!(
            score_primary_candidate(&q, id, title, None).is_some(),
            expected,
            "{title}"
        );
    }
}

#[test]
fn bbcode_stripping_removes_urls_and_img_tags_while_keeping_anchor_text() {
    let raw = "[img]https://imgur.com/earlydays.png[/img] [b]Check[/b] [url=https://steamcommunity.com/sharedfiles/filedetails/?id=123]Early Days[/url] https://example.com/daybreak";
    let cleaned = strip_bbcode_and_urls(raw);
    assert!(
        !cleaned.contains("imgur")
            && !cleaned.contains("steamcommunity")
            && !cleaned.contains("example.com")
    );
    assert!(cleaned.contains("Check") && cleaned.contains("Early Days"));
}

#[test]
fn steam_workshop_url_extracts_exact_id() {
    for raw_url in [
        "https://steamcommunity.com/sharedfiles/filedetails/?id=2396847377&searchtext=foo",
        "steamcommunity.com/workshop/filedetails/?searchtext=foo&id=2396847377",
        "www.steamcommunity.com/sharedfiles/filedetails?id=002396847377#comments",
        "steam://url/CommunityFilePage/2396847377/",
    ] {
        let q = parse_query(raw_url).unwrap();
        assert_eq!(q.exact_workshop_id, Some(2396847377), "url={raw_url}");
        assert!(q.terms.is_empty(), "url={raw_url}");
        assert_eq!(
            score_primary_candidate(&q, 2396847377, "广州增城", None),
            Some(MatchRank {
                tier: 0,
                sub_rank: 0
            })
        );
        assert!(score_primary_candidate(&q, 1, "foo", None).is_none());
    }

    assert_eq!(
        parse_query("https://steamcommunity.com/groups/example?id=2396847377")
            .unwrap()
            .exact_workshop_id,
        None
    );
}

#[test]
fn can_match_pinyin_precomputation_matches_query_shapes() {
    for (input, expected) in [
        ("广州", false),
        ("ab", false),
        ("12345", false),
        ("mission_", false),
        ("a b", false),
        ("!!!", false),
        ("guangzhou", true),
        ("guang zhou", true),
        ("guangzhou 8.06", true),
        ("广州 zengcheng", true),
    ] {
        assert_eq!(
            parse_query(input).unwrap().can_match_pinyin,
            expected,
            "{input:?}"
        );
    }
}

#[test]
fn preserves_all_terms_past_sixteen_for_final_scoring() {
    let words: Vec<String> = (1..=20).map(|i| format!("kw{i:02}")).collect();
    let full_query = words.join(" ");
    assert!(full_query.chars().count() <= 512);

    let parsed = parse_query(&full_query).unwrap();
    assert_eq!(parsed.terms.len(), 20);

    let (first_16, all_20) = (words[..16].join(" "), words.join(" "));
    assert!(score_primary_candidate(&parsed, 1001, &first_16, None).is_none());
    assert!(score_primary_candidate(&parsed, 1002, &all_20, None).is_some());
    assert!(score_title_only_candidate(&parsed, &first_16).is_none());
    assert!(score_title_only_candidate(&parsed, &all_20).is_some());
    assert!(score_desc_candidate(&parsed, &first_16).is_none());
    assert!(score_desc_candidate(&parsed, &all_20).is_some());
}
