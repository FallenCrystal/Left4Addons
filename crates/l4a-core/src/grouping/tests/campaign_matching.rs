use super::{make_addon, seed_local_addon, seed_local_desc, seed_ws, seed_ws_addon};
use crate::db::LocalDb;
use crate::grouping::rebuild_auto_bundles;
use l4a_protocol::{AddonId, BundleKind};
use std::collections::BTreeSet;

#[test]
fn excludes_yama_missing_texture_fix_and_survivor_expression_dependencies() {
    let db = LocalDb::open_in_memory().unwrap();

    // Yama Part 1 + Part 2 (same author) + third-party "地图缺失材质修复" & "Yama 缺失材质修复"
    seed_ws_addon(
        &db,
        101,
        "[101] Yama_Part1.vpk",
        Some("Yama"),
        Some("Kuroda"),
        &["Campaign"],
        &["l4d_yama_1"],
    );
    seed_ws_addon(&db, 102, "[102] Yama_Part2.vpk", None, None, &[], &[]); // Part 2 VPK missing addoninfo.txt!
    seed_ws_addon(
        &db,
        103,
        "[103] Map_Missing_Texture_Fix.vpk",
        Some("地图缺失材质修复"),
        Some("Fixer"),
        &["Campaign"],
        &[],
    );
    seed_ws_addon(
        &db,
        104,
        "[104] Yama_Texture_Fix.vpk",
        Some("Yama 缺失材质修复"),
        Some("Kuroda"),
        &["Campaign"],
        &[],
    );

    // Survivor facial expression depending on survivor base model -> must NEVER bundle
    seed_ws_addon(
        &db,
        201,
        "201.vpk",
        Some("Zoey Facial Expressions"),
        Some("ModelerA"),
        &["Survivor"],
        &[],
    );
    seed_ws_addon(
        &db,
        202,
        "202.vpk",
        Some("Zoey Base Model"),
        Some("ModelerA"),
        &["Survivor"],
        &[],
    );

    seed_ws(
        &db,
        101,
        "Yama (Part 1 - Maps)",
        "76561198000000001",
        &["Campaigns"],
        &[102],
    );
    seed_ws(
        &db,
        102,
        "Yama (Part 2 - Materials)",
        "76561198000000001",
        &["Campaigns"],
        &[],
    );
    // Fix mods declare Yama (101) as required dependency on Workshop
    seed_ws(
        &db,
        103,
        "地图缺失材质修复",
        "76561198000000099",
        &["Campaigns"],
        &[101],
    );
    seed_ws(
        &db,
        104,
        "Yama 缺失材质修复",
        "76561198000000001",
        &["Campaigns"],
        &[101],
    );
    seed_ws(
        &db,
        201,
        "Zoey Facial Expressions",
        "76561198000000055",
        &["Survivors"],
        &[202],
    );
    seed_ws(
        &db,
        202,
        "Zoey Base Model",
        "76561198000000055",
        &["Survivors"],
        &[],
    );

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 1);
    assert_eq!(bundles[0].name, "Yama");
    assert_eq!(bundles[0].kind, BundleKind::DependencyGraph);
    assert_eq!(
        bundles[0].member_addon_ids,
        vec![AddonId("ws:101".into()), AddonId("ws:102".into())]
    );
}

#[test]
fn shared_dependency_cannot_bridge_campaign_releases() {
    let db = LocalDb::open_in_memory().unwrap();
    for (wid, title, maps, dependencies) in [
        (301, "City Escape v1", &["ce_first"][..], &[303][..]),
        (
            302,
            "City Escape v2",
            &["ce_first", "ce_second"][..],
            &[303][..],
        ),
        (303, "City Escape Textures", &[][..], &[][..]),
    ] {
        let mut addon = make_addon(
            &format!("ws:{wid}"),
            Some(wid),
            &format!("{wid}.vpk"),
            Some(title),
            Some("Mapper"),
            &[],
            maps,
        );
        addon.version = None;
        db.upsert_addon(&addon).unwrap();
        seed_ws(&db, wid, title, "76561198000000001", &[], dependencies);
    }

    assert!(rebuild_auto_bundles(&db).unwrap().is_empty());
}

#[test]
fn shared_dependency_cannot_bridge_different_campaigns() {
    let db = LocalDb::open_in_memory().unwrap();
    for (wid, addon_title, workshop_title, maps, dependencies) in [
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
            &["forest1"][..],
            &[403, 405][..],
        ),
        (
            403,
            "Harbor Run Assets",
            "Forest Run Assets",
            &[][..],
            &[][..],
        ),
        (
            404,
            "Harbor Run Part 2",
            "Harbor Run Part 2",
            &[][..],
            &[][..],
        ),
        (
            405,
            "Forest Run Part 4",
            "Forest Run Part 4",
            &[][..],
            &[][..],
        ),
    ] {
        seed_ws_addon(
            &db,
            wid,
            &format!("{wid}.vpk"),
            Some(addon_title),
            Some("Mapper"),
            &[],
            maps,
        );
        seed_ws(
            &db,
            wid,
            workshop_title,
            "76561198000000001",
            &[],
            dependencies,
        );
    }

    let bundles = rebuild_auto_bundles(&db).unwrap();
    let harbor = bundles.iter().find(|b| b.name == "Harbor Run").unwrap();
    let forest = bundles.iter().find(|b| b.name == "Forest Run").unwrap();
    for (bundle, parts) in [
        (harbor, ["ws:401", "ws:404"]),
        (forest, ["ws:402", "ws:405"]),
    ] {
        for part in parts {
            assert!(bundle.member_addon_ids.contains(&AddonId(part.into())));
        }
    }
}

#[test]
fn workshop_fix_title_excludes_a_vpk_with_copied_campaign_metadata() {
    let db = LocalDb::open_in_memory().unwrap();
    for (wid, workshop_title, maps) in [
        (401, "City Escape", &["ce_first"][..]),
        (402, "City Escape", &[][..]),
        (403, "City Escape Missing Textures Fix", &[][..]),
    ] {
        seed_ws_addon(
            &db,
            wid,
            &format!("{wid}.vpk"),
            Some("City Escape"),
            Some("Mapper"),
            &[],
            maps,
        );
        seed_ws(&db, wid, workshop_title, "76561198000000001", &[], &[]);
    }

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 1);
    assert_eq!(
        bundles[0].member_addon_ids,
        vec![AddonId("ws:401".into()), AddonId("ws:402".into())]
    );
}

#[test]
fn only_disjoint_map_splits_can_override_same_title_version_conflicts() {
    for (second_maps, expected_bundles) in
        [(&["CE_FIRST", "ce_second"][..], 0), (&["ce_second"][..], 1)]
    {
        let db = LocalDb::open_in_memory().unwrap();
        for (file, version, maps) in [
            ("archive.vpk", Some("1.0"), &["ce_first"][..]),
            ("bonus.vpk", Some("2.0"), second_maps),
            ("content.vpk", None, &[][..]),
        ] {
            let mut addon = make_addon(
                file,
                None,
                file,
                Some("City Escape"),
                Some("Mapper"),
                &[],
                maps,
            );
            addon.version = version.map(str::to_string);
            db.upsert_addon(&addon).unwrap();
        }

        let bundles = rebuild_auto_bundles(&db).unwrap();
        assert_eq!(bundles.len(), expected_bundles);
    }
}

#[test]
fn orders_roman_parts_beyond_ten() {
    let db = LocalDb::open_in_memory().unwrap();
    for (id, title, maps) in [
        ("hash:a", "City Escape Part XII", &["ce_twelfth"][..]),
        ("hash:b", "City Escape (Part XIV)", &[][..]),
        ("hash:c", "City Escape Part XI", &["ce_eleventh"][..]),
    ] {
        seed_local_addon(
            &db,
            id,
            &format!("{}.vpk", &id[5..]),
            Some(title),
            Some("Mapper"),
            &[],
            maps,
        );
    }

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 1);
    assert_eq!(
        bundles[0].member_addon_ids,
        ["hash:c", "hash:a", "hash:b"].map(|id| AddonId(id.into()))
    );
}

#[test]
fn equal_length_shared_titles_choose_a_stable_bundle_name() {
    let db = LocalDb::open_in_memory().unwrap();
    for (wid, maps) in [(501, &["alpha_first"][..]), (502, &[][..])] {
        seed_ws_addon(
            &db,
            wid,
            &format!("{wid}.vpk"),
            Some("Alpha Town"),
            Some("Mapper"),
            &[],
            maps,
        );
        seed_ws(&db, wid, "Bravo Town", "76561198000000001", &[], &[]);
    }

    for _ in 0..16 {
        let bundles = rebuild_auto_bundles(&db).unwrap();
        assert_eq!(bundles.len(), 1);
        assert_eq!(bundles[0].name, "Alpha Town");
    }
}

#[test]
fn groups_local_attachment_campaign_parts_and_ignores_sdk_boilerplate_templates() {
    let db = LocalDb::open_in_memory().unwrap();

    // Case 1: Local 3-part campaign where all VPKs copied identical addoninfo.txt ("寂静岭")
    let sh_desc = "Classic Silent Hill custom campaign";
    seed_local_desc(
        &db,
        "hash:sh1",
        "silenthill_part1.vpk",
        Some("寂静岭"),
        Some("MapperSH"),
        sh_desc,
        &["Campaign"],
        &["sh_m1", "sh_m2"],
    );
    seed_local_desc(
        &db,
        "hash:sh2",
        "silenthill_part2.vpk",
        Some("寂静岭"),
        Some("MapperSH"),
        sh_desc,
        &[],
        &[],
    ); // Part 2 only has models/materials!
    seed_local_addon(
        &db,
        "hash:sh3",
        "silenthill_part3.vpk",
        None,
        None,
        &[],
        &[],
    ); // Part 3 has NO addoninfo.txt at all!

    // Case 2: Versioned root + Part 1 + Part 2 (v1 广西-南宁 regression test)
    seed_local_addon(
        &db,
        "hash:nn_root",
        "nn_main.vpk",
        Some("广西-南宁 V1.15.1"),
        Some("HerobrineAce"),
        &["Campaign", "Map"],
        &["nn_m1"],
    );
    seed_local_addon(
        &db,
        "hash:nn_p1",
        "nn_1.vpk",
        Some("广西-南宁 V1.15.1 Part 1"),
        Some("HerobrineAce"),
        &[],
        &[],
    );
    seed_local_addon(
        &db,
        "hash:nn_p2",
        "nn_2.vpk",
        Some("广西-南宁 V1.15.1 Part 2"),
        Some("HerobrineAce"),
        &[],
        &[],
    );

    // Case 3: Two unrelated maps leaving Valve SDK sample "Dead Line" / "AUTHOR_NAME" untouched -> must NOT group!
    let sdk_desc = "Same copied SDK description text";
    seed_local_desc(
        &db,
        "hash:sdk_a",
        "alpha_custom.vpk",
        Some("Dead Line"),
        Some("AUTHOR_NAME"),
        sdk_desc,
        &["Campaign"],
        &["alpha_m1"],
    );
    seed_local_desc(
        &db,
        "hash:sdk_b",
        "omega_custom.vpk",
        Some("Dead Line"),
        Some("AUTHOR_NAME"),
        sdk_desc,
        &["Campaign"],
        &["omega_m1"],
    );

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 2);

    let nn = bundles
        .iter()
        .find(|b| b.name == "广西-南宁")
        .expect("广西-南宁 bundle");
    assert_eq!(
        nn.member_addon_ids,
        vec![
            AddonId("hash:nn_root".into()),
            AddonId("hash:nn_p1".into()),
            AddonId("hash:nn_p2".into()),
        ]
    );

    let sh = bundles
        .iter()
        .find(|b| b.name == "寂静岭")
        .expect("寂静岭 bundle");
    assert_eq!(
        sh.member_addon_ids,
        vec![
            AddonId("hash:sh1".into()),
            AddonId("hash:sh2".into()),
            AddonId("hash:sh3".into()),
        ]
    );
}

#[test]
fn groups_identical_local_campaign_packages_with_different_filenames() {
    let db = LocalDb::open_in_memory().unwrap();

    // Local campaign split into arbitrary filenames (a.vpk, b.vpk) with identical addoninfo
    let desc = "Five-chapter gothic moorland survival campaign.";
    seed_local_desc(
        &db,
        "hash:loc_a",
        "archive_main.vpk",
        Some("Bloody Moors"),
        Some(" MoorsTeam "),
        desc,
        &["Campaign"],
        &["bm_m1", "bm_m2"],
    );
    seed_local_desc(
        &db,
        "hash:loc_b",
        "extra_pack.vpk",
        Some("Bloody Moors"),
        Some("MoorsTeam"),
        desc,
        &[],
        &[],
    );

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 1);
    assert_eq!(bundles[0].name, "Bloody Moors");
    assert_eq!(
        bundles[0].member_addon_ids,
        vec![AddonId("hash:loc_a".into()), AddonId("hash:loc_b".into())]
    );
}

#[test]
fn covers_compound_assets_trailing_versions_cjk_roots_and_fix_annotated_campaigns() {
    let db = LocalDb::open_in_memory().unwrap();

    // 1. Compound asset qualifier `(Models & Materials)` + `Weapon`/`Infected` content flags on Part 2
    seed_ws_addon(
        &db,
        5001,
        "[5001] Yama_Maps.vpk",
        Some("Yama (Maps)"),
        Some("Kuroda"),
        &["Campaign", "Map"],
        &["l4d_yama_1"],
    );
    seed_ws_addon(
        &db,
        5002,
        "[5002] Yama_Assets.vpk",
        Some("Yama (Models & Materials)"),
        Some("Kuroda"),
        &["Infected", "Weapon"],
        &[],
    );

    // 2. Trailing version after `Part N` + English number words `Chapter One` / `Chapter Two`
    seed_local_addon(
        &db,
        "hash:ch1",
        "pripyat_ch1.vpk",
        Some("Pripyat: Chapter One v2.1"),
        Some("ZoneTeam"),
        &["Campaign", "Map"],
        &["pr_m1"],
    );
    seed_local_addon(
        &db,
        "hash:ch2",
        "pripyat_ch2.vpk",
        Some("Pripyat: Chapter Two v2.1"),
        Some("ZoneTeam"),
        &["Campaign", "Map"],
        &["pr_m2"],
    );

    // 3. 2-char CJK campaign (`樱花_1.vpk` + `樱花_2.vpk`) with `汉化修复版` in shared campaign title + hotfix version split
    for (id, file, ver, cats, maps) in [
        (
            "hash:yh1",
            "樱花_1.vpk",
            "1.2",
            &["Campaign", "Map"][..],
            &["yh_m1"][..],
        ),
        ("hash:yh2", "樱花_2.vpk", "1.0", &[][..], &[][..]),
    ] {
        let mut addon = make_addon(
            id,
            None,
            file,
            Some("樱花 (汉化修复版)"),
            Some("SakuraDev"),
            cats,
            maps,
        );
        addon.version = Some(ver.into());
        db.upsert_addon(&addon).unwrap();
    }

    // 4. Generic standalone fix titles (`地图缺失材质修复`) must still NEVER merge!
    let fix_desc = "Same generic fix desc";
    seed_local_desc(
        &db,
        "hash:fix_a",
        "missing_tex_a.vpk",
        Some("地图缺失材质修复"),
        Some("Fixer"),
        fix_desc,
        &["Campaign"],
        &["fix_m1"],
    );
    seed_local_desc(
        &db,
        "hash:fix_b",
        "missing_tex_b.vpk",
        Some("地图缺失材质修复"),
        Some("Fixer"),
        fix_desc,
        &[],
        &[],
    );

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 3);
    let names: BTreeSet<String> = bundles.iter().map(|b| b.name.clone()).collect();
    assert!(names.contains("Yama"));
    assert!(names.contains("Pripyat"));
    assert!(names.contains("樱花 (汉化修复版)"));
}

#[test]
fn preserves_locked_bundle_ids_and_members_when_later_parts_share_root_and_author() {
    let db = LocalDb::open_in_memory().unwrap();
    seed_local_addon(
        &db,
        "hash:ag1",
        "afterglow_1.vpk",
        None,
        Some("Mapper"),
        &["Campaign", "Map"],
        &["ag_m1"],
    );
    seed_local_addon(
        &db,
        "hash:ag2",
        "afterglow_2.vpk",
        None,
        Some("Mapper"),
        &[],
        &[],
    );

    let initial = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(initial.len(), 1);
    let locked_id = initial[0].id.clone();
    db.set_bundle_locked(&locked_id, true).unwrap();

    // Scan two new parts with the exact same root ("afterglow") and author ("Mapper")
    seed_local_addon(
        &db,
        "hash:ag3",
        "afterglow_3.vpk",
        None,
        Some("Mapper"),
        &["Campaign", "Map"],
        &["ag_m3"],
    );
    seed_local_addon(
        &db,
        "hash:ag4",
        "afterglow_4.vpk",
        None,
        Some("Mapper"),
        &[],
        &[],
    );

    let rebuilt = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(rebuilt.len(), 2);
    let original = rebuilt
        .iter()
        .find(|b| b.id == locked_id)
        .expect("locked bundle preserved");
    assert!(original.locked);
    assert_eq!(
        original.member_addon_ids,
        vec![AddonId("hash:ag1".into()), AddonId("hash:ag2".into())]
    );

    let extra = rebuilt
        .iter()
        .find(|b| b.id != locked_id)
        .expect("new unlocked bundle gets non-colliding ID");
    assert!(!extra.locked);
    assert_eq!(
        extra.member_addon_ids,
        vec![AddonId("hash:ag3".into()), AddonId("hash:ag4".into())]
    );
}
