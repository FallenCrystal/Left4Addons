use super::{assert_bundle, ids, make_addon, TestDb, CAMP_MAP, CREATOR_1, NONE};
use crate::grouping::rebuild_auto_bundles;
use l4a_protocol::BundleKind;
use std::collections::BTreeSet;

#[test]
fn excludes_yama_missing_texture_fix_and_survivor_expression_dependencies() {
    let db = TestDb::new();

    // Yama Part 1 + Part 2 (same author) + third-party "地图缺失材质修复" & "Yama 缺失材质修复"
    db.ws1(
        101,
        "[101] Yama_Part1.vpk",
        "Yama",
        "Kuroda",
        "Campaign",
        "l4d_yama_1",
    );
    db.ws_part(102, "[102] Yama_Part2.vpk", "", ""); // Part 2 VPK missing addoninfo.txt!
    db.ws1(
        103,
        "[103] Map_Missing_Texture_Fix.vpk",
        "地图缺失材质修复",
        "Fixer",
        "Campaign",
        "",
    );
    db.ws1(
        104,
        "[104] Yama_Texture_Fix.vpk",
        "Yama 缺失材质修复",
        "Kuroda",
        "Campaign",
        "",
    );

    // Survivor facial expression depending on survivor base model -> must NEVER bundle
    db.ws1(
        201,
        "201.vpk",
        "Zoey Facial Expressions",
        "ModelerA",
        "Survivor",
        "",
    );
    db.ws1(
        202,
        "202.vpk",
        "Zoey Base Model",
        "ModelerA",
        "Survivor",
        "",
    );

    let (c99, c55) = ("76561198000000099", "76561198000000055");
    db.snap1(101, "Yama (Part 1 - Maps)", CREATOR_1, "Campaigns", &[102]);
    db.snap1(
        102,
        "Yama (Part 2 - Materials)",
        CREATOR_1,
        "Campaigns",
        &[],
    );
    // Fix mods declare Yama (101) as required dependency on Workshop
    db.snap1(103, "地图缺失材质修复", c99, "Campaigns", &[101]);
    db.snap1(104, "Yama 缺失材质修复", CREATOR_1, "Campaigns", &[101]);
    db.snap1(201, "Zoey Facial Expressions", c55, "Survivors", &[202]);
    db.snap1(202, "Zoey Base Model", c55, "Survivors", &[]);

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 1);
    assert_eq!(bundles[0].kind, BundleKind::DependencyGraph);
    assert_bundle(&bundles, "Yama", &["ws:101", "ws:102"]);
}

#[test]
fn shared_dependency_cannot_bridge_campaign_releases() {
    let db = TestDb::new();
    for (wid, title, maps, deps) in [
        (301, "City Escape v1", &["ce_first"][..], &[303][..]),
        (302, "City Escape v2", &["ce_first", "ce_second"], &[303]),
        (303, "City Escape Textures", NONE, &[]),
    ] {
        let mut addon = make_addon(
            &format!("ws:{wid}"),
            Some(wid),
            &format!("{wid}.vpk"),
            Some(title),
            Some("Mapper"),
            NONE,
            maps,
        );
        addon.version = None;
        db.upsert_addon(&addon).unwrap();
        db.snap(wid, title, CREATOR_1, NONE, deps);
    }

    assert!(rebuild_auto_bundles(&db).unwrap().is_empty());
}

#[test]
fn shared_dependency_cannot_bridge_different_campaigns() {
    let db = TestDb::new();
    for (wid, addon_title, ws_title, maps, deps) in [
        (
            401,
            "Harbor Run Part 1",
            "Harbor Run Part 1",
            &["harbor1"][..],
            &[403, 404][..],
        ),
        (
            402,
            "Forest Run Part 3",
            "Forest Run Part 3",
            &["forest1"],
            &[403, 405],
        ),
        (403, "Harbor Run Assets", "Forest Run Assets", NONE, &[]),
        (404, "Harbor Run Part 2", "Harbor Run Part 2", NONE, &[]),
        (405, "Forest Run Part 4", "Forest Run Part 4", NONE, &[]),
    ] {
        db.ws(
            wid,
            &format!("{wid}.vpk"),
            addon_title,
            "Mapper",
            NONE,
            maps,
        );
        db.snap(wid, ws_title, CREATOR_1, NONE, deps);
    }

    let bundles = rebuild_auto_bundles(&db).unwrap();
    for (name, parts) in [
        ("Harbor Run", ["ws:401", "ws:404"]),
        ("Forest Run", ["ws:402", "ws:405"]),
    ] {
        let b = bundles.iter().find(|b| b.name == name).unwrap();
        for part in parts {
            assert!(b.member_addon_ids.contains(&ids(&[part])[0]));
        }
    }
}

#[test]
fn workshop_fix_title_excludes_a_vpk_with_copied_campaign_metadata() {
    let db = TestDb::new();
    for (wid, ws_title, maps) in [
        (401, "City Escape", &["ce_first"][..]),
        (402, "City Escape", NONE),
        (403, "City Escape Missing Textures Fix", NONE),
    ] {
        db.ws(
            wid,
            &format!("{wid}.vpk"),
            "City Escape",
            "Mapper",
            NONE,
            maps,
        );
        db.snap0(wid, ws_title, CREATOR_1);
    }

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 1);
    assert_eq!(bundles[0].member_addon_ids, ids(&["ws:401", "ws:402"]));
}

#[test]
fn only_disjoint_map_splits_can_override_same_title_version_conflicts() {
    for (second_maps, expected_bundles) in
        [(&["CE_FIRST", "ce_second"][..], 0), (&["ce_second"][..], 1)]
    {
        let db = TestDb::new();
        for (file, ver, maps) in [
            ("archive.vpk", Some("1.0"), &["ce_first"][..]),
            ("bonus.vpk", Some("2.0"), second_maps),
            ("content.vpk", None, NONE),
        ] {
            db.local_ver(file, file, "City Escape", "Mapper", ver, NONE, maps);
        }

        let bundles = rebuild_auto_bundles(&db).unwrap();
        assert_eq!(bundles.len(), expected_bundles);
    }
}

#[test]
fn orders_roman_parts_beyond_ten() {
    let db = TestDb::new();
    for (id, title, maps) in [
        ("hash:a", "City Escape Part XII", &["ce_twelfth"][..]),
        ("hash:b", "City Escape (Part XIV)", NONE),
        ("hash:c", "City Escape Part XI", &["ce_eleventh"]),
    ] {
        db.local(
            id,
            &format!("{}.vpk", &id[5..]),
            title,
            "Mapper",
            NONE,
            maps,
        );
    }

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 1);
    assert_eq!(
        bundles[0].member_addon_ids,
        ids(&["hash:c", "hash:a", "hash:b"])
    );
}

#[test]
fn equal_length_shared_titles_choose_a_stable_bundle_name() {
    let db = TestDb::new();
    for (wid, maps) in [(501, &["alpha_first"][..]), (502, NONE)] {
        db.ws(
            wid,
            &format!("{wid}.vpk"),
            "Alpha Town",
            "Mapper",
            NONE,
            maps,
        );
        db.snap0(wid, "Bravo Town", CREATOR_1);
    }

    for _ in 0..16 {
        let bundles = rebuild_auto_bundles(&db).unwrap();
        assert_eq!(bundles.len(), 1);
        assert_eq!(bundles[0].name, "Alpha Town");
    }
}

#[test]
fn groups_local_attachment_campaign_parts_and_ignores_sdk_boilerplate_templates() {
    let db = TestDb::new();

    // Case 1: Local 3-part campaign where all VPKs copied identical addoninfo.txt ("寂静岭")
    let d1 = "Classic Silent Hill custom campaign";
    db.desc_camp(
        "hash:sh1",
        "silenthill_part1.vpk",
        "寂静岭",
        "MapperSH",
        d1,
        &["sh_m1", "sh_m2"],
    );
    db.desc_part("hash:sh2", "silenthill_part2.vpk", "寂静岭", "MapperSH", d1); // Part 2 only has models/materials!
    db.part("hash:sh3", "silenthill_part3.vpk", "", ""); // Part 3 has NO addoninfo.txt at all!

    // Case 2: Versioned root + Part 1 + Part 2 (v1 广西-南宁 regression test)
    db.camp(
        "hash:nn_root",
        "nn_main.vpk",
        "广西-南宁 V1.15.1",
        "HerobrineAce",
        "nn_m1",
    );
    db.part(
        "hash:nn_p1",
        "nn_1.vpk",
        "广西-南宁 V1.15.1 Part 1",
        "HerobrineAce",
    );
    db.part(
        "hash:nn_p2",
        "nn_2.vpk",
        "广西-南宁 V1.15.1 Part 2",
        "HerobrineAce",
    );

    // Case 3: Two unrelated maps leaving Valve SDK sample "Dead Line" / "AUTHOR_NAME" untouched -> must NOT group!
    let d2 = "Same copied SDK description text";
    db.desc_camp(
        "hash:sdk_a",
        "alpha_custom.vpk",
        "Dead Line",
        "AUTHOR_NAME",
        d2,
        &["alpha_m1"],
    );
    db.desc_camp(
        "hash:sdk_b",
        "omega_custom.vpk",
        "Dead Line",
        "AUTHOR_NAME",
        d2,
        &["omega_m1"],
    );

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 2);
    assert_bundle(
        &bundles,
        "广西-南宁",
        &["hash:nn_root", "hash:nn_p1", "hash:nn_p2"],
    );
    assert_bundle(&bundles, "寂静岭", &["hash:sh1", "hash:sh2", "hash:sh3"]);
}

#[test]
fn groups_identical_local_campaign_packages_with_different_filenames() {
    let db = TestDb::new();

    // Local campaign split into arbitrary filenames (a.vpk, b.vpk) with identical addoninfo
    let d = "Five-chapter gothic moorland survival campaign.";
    db.desc_camp(
        "hash:loc_a",
        "archive_main.vpk",
        "Bloody Moors",
        " MoorsTeam ",
        d,
        &["bm_m1", "bm_m2"],
    );
    db.desc_part(
        "hash:loc_b",
        "extra_pack.vpk",
        "Bloody Moors",
        "MoorsTeam",
        d,
    );

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 1);
    assert_bundle(&bundles, "Bloody Moors", &["hash:loc_a", "hash:loc_b"]);
}

#[test]
fn covers_compound_assets_trailing_versions_cjk_roots_and_fix_annotated_campaigns() {
    let db = TestDb::new();

    // 1. Compound asset qualifier `(Models & Materials)` + `Weapon`/`Infected` content flags on Part 2
    db.ws_camp(
        5001,
        "[5001] Yama_Maps.vpk",
        "Yama (Maps)",
        "Kuroda",
        "l4d_yama_1",
    );
    db.ws(
        5002,
        "[5002] Yama_Assets.vpk",
        "Yama (Models & Materials)",
        "Kuroda",
        &["Infected", "Weapon"],
        NONE,
    );

    // 2. Trailing version after `Part N` + English number words `Chapter One` / `Chapter Two`
    db.camp(
        "hash:ch1",
        "pripyat_ch1.vpk",
        "Pripyat: Chapter One v2.1",
        "ZoneTeam",
        "pr_m1",
    );
    db.camp(
        "hash:ch2",
        "pripyat_ch2.vpk",
        "Pripyat: Chapter Two v2.1",
        "ZoneTeam",
        "pr_m2",
    );

    // 3. 2-char CJK campaign (`樱花_1.vpk` + `樱花_2.vpk`) with `汉化修复版` in shared campaign title + hotfix version split
    for (id, file, ver, cats, maps) in [
        ("hash:yh1", "樱花_1.vpk", "1.2", CAMP_MAP, &["yh_m1"][..]),
        ("hash:yh2", "樱花_2.vpk", "1.0", NONE, NONE),
    ] {
        db.local_ver(
            id,
            file,
            "樱花 (汉化修复版)",
            "SakuraDev",
            Some(ver),
            cats,
            maps,
        );
    }

    // 4. Generic standalone fix titles (`地图缺失材质修复`) must still NEVER merge!
    let d3 = "Same generic fix desc";
    db.desc_camp(
        "hash:fix_a",
        "missing_tex_a.vpk",
        "地图缺失材质修复",
        "Fixer",
        d3,
        &["fix_m1"],
    );
    db.desc_part(
        "hash:fix_b",
        "missing_tex_b.vpk",
        "地图缺失材质修复",
        "Fixer",
        d3,
    );

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 3);
    let names: BTreeSet<String> = bundles.iter().map(|b| b.name.clone()).collect();
    for expected in ["Yama", "Pripyat", "樱花 (汉化修复版)"] {
        assert!(names.contains(expected));
    }
}

#[test]
fn preserves_locked_bundle_ids_and_members_when_later_parts_share_root_and_author() {
    let db = TestDb::new();
    db.camp("hash:ag1", "afterglow_1.vpk", "", "Mapper", "ag_m1");
    db.part("hash:ag2", "afterglow_2.vpk", "", "Mapper");

    let initial = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(initial.len(), 1);
    let locked_id = initial[0].id.clone();
    db.set_bundle_locked(&locked_id, true).unwrap();

    // Scan two new parts with the exact same root ("afterglow") and author ("Mapper")
    db.camp("hash:ag3", "afterglow_3.vpk", "", "Mapper", "ag_m3");
    db.part("hash:ag4", "afterglow_4.vpk", "", "Mapper");

    let rebuilt = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(rebuilt.len(), 2);
    let original = rebuilt
        .iter()
        .find(|b| b.id == locked_id)
        .expect("locked bundle preserved");
    assert!(original.locked);
    assert_eq!(original.member_addon_ids, ids(&["hash:ag1", "hash:ag2"]));

    let extra = rebuilt
        .iter()
        .find(|b| b.id != locked_id)
        .expect("new unlocked bundle gets non-colliding ID");
    assert!(!extra.locked);
    assert_eq!(extra.member_addon_ids, ids(&["hash:ag3", "hash:ag4"]));
}
