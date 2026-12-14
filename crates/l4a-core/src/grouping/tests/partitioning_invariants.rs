use super::{make_addon, seed_local_addon, seed_ws, seed_ws_addon, seed_ws_creator};
use crate::db::LocalDb;
use crate::grouping::rebuild_auto_bundles;
use l4a_protocol::AddonId;

#[test]
fn assigns_local_parts_to_a_matching_workshop_release() {
    let db = LocalDb::open_in_memory().unwrap();
    for (wid, title) in [
        (601, "City Escape v1 Part 1"),
        (602, "City Escape v2 Part 1"),
    ] {
        seed_ws_addon(
            &db,
            wid,
            &format!("{wid}.vpk"),
            Some(title),
            Some("Mapper"),
            &["Campaign"],
            &["ce_first"],
        );
        seed_ws(&db, wid, title, "76561198000000001", &[], &[]);
    }
    for (id, file, title) in [
        ("hash:v1", "archive.vpk", "City Escape v1 Part 2"),
        ("hash:ambiguous", "misc.vpk", "City Escape Part 3"),
    ] {
        seed_local_addon(&db, id, file, Some(title), Some("Mapper"), &[], &[]);
    }

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 1);
    assert_eq!(
        bundles[0].member_addon_ids,
        vec![AddonId("ws:601".into()), AddonId("hash:v1".into())]
    );
}

#[test]
fn enforces_author_compatibility_with_single_steam_id_and_disjoint_bundle_membership() {
    let db = LocalDb::open_in_memory().unwrap();

    // Workshop Outpost Part 1 by Mapper (with Steam ID) + Local Outpost Part 2 by Dana (no Steam ID) -> must NOT bundle!
    seed_ws_addon(
        &db,
        701,
        "[701] Outpost_Part1.vpk",
        Some("Outpost Part 1"),
        Some("Mapper"),
        &["Campaign", "Map"],
        &["op_m1"],
    );
    seed_ws_creator(
        &db,
        701,
        "Outpost Part 1",
        "76561198000000111",
        "Mapper",
        &["Campaigns"],
        &[],
    );

    seed_local_addon(
        &db,
        "hash:702",
        "outpost_part2_dana.vpk",
        Some("Outpost Part 2"),
        Some("Dana"),
        &[],
        &[],
    );
    assert!(rebuild_auto_bundles(&db).unwrap().is_empty());

    // Adding Mapper's local Part 2 groups ONLY Mapper's parts while keeping Dana's separate
    seed_local_addon(
        &db,
        "hash:703",
        "outpost_part2_mapper.vpk",
        Some("Outpost Part 2"),
        Some("Mapper"),
        &[],
        &[],
    );
    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 1);
    assert_eq!(
        bundles[0].member_addon_ids,
        vec![AddonId("ws:701".into()), AddonId("hash:703".into())]
    );

    // VPK with distinct AddonInfo ("Alpha Valley") and Workshop ("Beta Ridge") roots must never appear in two bundles
    let db2 = LocalDb::open_in_memory().unwrap();
    seed_ws_addon(
        &db2,
        801,
        "801.vpk",
        Some("Alpha Valley"),
        Some("DualAuthor"),
        &["Campaign", "Map"],
        &["av_m1"],
    );
    seed_ws_creator(
        &db2,
        801,
        "Beta Ridge",
        "76561198000000222",
        "DualAuthor",
        &["Campaigns"],
        &[],
    );
    seed_local_addon(
        &db2,
        "hash:802",
        "alpha_p2.vpk",
        Some("Alpha Valley Part 2"),
        Some("DualAuthor"),
        &[],
        &[],
    );
    seed_local_addon(
        &db2,
        "hash:803",
        "beta_p1.vpk",
        Some("Beta Ridge Part 1"),
        Some("DualAuthor"),
        &["Campaign", "Map"],
        &["br_m1"],
    );
    seed_local_addon(
        &db2,
        "hash:804",
        "beta_p2.vpk",
        Some("Beta Ridge Part 2"),
        Some("DualAuthor"),
        &[],
        &[],
    );

    let bundles2 = rebuild_auto_bundles(&db2).unwrap();
    let owners = bundles2
        .iter()
        .filter(|b| b.member_addon_ids.contains(&AddonId("ws:801".into())))
        .count();
    assert_eq!(owners, 1);
}

#[test]
fn separates_underscore_fix_patches_campaign_releases_chinese_bufen_and_huge_asset_ranks() {
    let db = LocalDb::open_in_memory().unwrap();

    // 1. Underscore-delimited standalone fix (`river_run_texture_fix.vpk`) copying campaign AddonInfo title
    seed_local_addon(
        &db,
        "hash:rr1",
        "river_run_part1.vpk",
        Some("River Run Part 1"),
        Some("RiverDev"),
        &["Campaign", "Map"],
        &["rr_m1"],
    );
    seed_local_addon(
        &db,
        "hash:rr2",
        "river_run_part2.vpk",
        Some("River Run Part 2"),
        Some("RiverDev"),
        &[],
        &[],
    );
    seed_local_addon(
        &db,
        "hash:rr_fix",
        "river_run_texture_fix.vpk",
        Some("River Run"),
        Some("RiverDev"),
        &["Campaign"],
        &[],
    );

    // 2. Separately installed v1 and v2 multi-part campaign releases stay in separate bundles
    for (id, fname, title, ver) in [
        (
            "hash:ct_v1_p1",
            "citadel_v1_p1.vpk",
            "Citadel v1 Part 1",
            "1.0",
        ),
        (
            "hash:ct_v1_p2",
            "citadel_v1_p2.vpk",
            "Citadel v1 Part 2",
            "1.0",
        ),
        (
            "hash:ct_v2_p1",
            "citadel_v2_p1.vpk",
            "Citadel v2 Part 1",
            "2.0",
        ),
        (
            "hash:ct_v2_p2",
            "citadel_v2_p2.vpk",
            "Citadel v2 Part 2",
            "2.0",
        ),
    ] {
        let is_p1 = id.ends_with("p1");
        let mut addon = make_addon(
            id,
            None,
            fname,
            Some(title),
            Some("CitadelTeam"),
            if is_p1 { &["Campaign", "Map"] } else { &[] },
            if is_p1 { &["ct_m1"] } else { &[] },
        );
        addon.version = Some(ver.into());
        db.upsert_addon(&addon).unwrap();
    }

    // 3. Full two-character Chinese suffix `第1部分` / `第2部分` + huge u32::MAX asset suffix
    seed_local_addon(
        &db,
        "hash:yz1",
        "alpha_pack.vpk",
        Some("远征 第1部分"),
        Some("CNMapper"),
        &["Campaign", "Map"],
        &["yz_m1"],
    );
    seed_local_addon(
        &db,
        "hash:yz2",
        "beta_pack.vpk",
        Some("远征 第2部分"),
        Some("CNMapper"),
        &[],
        &[],
    );
    seed_local_addon(
        &db,
        "hash:yz_tex",
        "gamma_pack.vpk",
        Some("远征 Textures 4294967295"),
        Some("CNMapper"),
        &[],
        &[],
    );

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 4);

    let rr = bundles
        .iter()
        .find(|b| b.name == "River Run")
        .expect("River Run bundle");
    assert_eq!(
        rr.member_addon_ids,
        vec![AddonId("hash:rr1".into()), AddonId("hash:rr2".into())]
    );

    let citadel_bundles: Vec<_> = bundles.iter().filter(|b| b.name == "Citadel").collect();
    assert_eq!(citadel_bundles.len(), 2);
    assert!(citadel_bundles
        .iter()
        .all(|b| b.member_addon_ids.len() == 2));

    let yz = bundles
        .iter()
        .find(|b| b.name == "远征")
        .expect("远征 bundle");
    assert_eq!(
        yz.member_addon_ids,
        vec![
            AddonId("hash:yz1".into()),
            AddonId("hash:yz2".into()),
            AddonId("hash:yz_tex".into()),
        ]
    );
}

#[test]
fn wildcard_clustering_is_order_independent_and_cjk_versions_stay_separate() {
    let db = LocalDb::open_in_memory().unwrap();

    // hash:111 (authorless Part 2) sorts BEFORE hash:222 (Dana Part 2) and ws:701 (Mapper Part 1):
    // must still attach hash:111 to Mapper's Part 1 instead of being stolen by Dana!
    seed_local_addon(
        &db,
        "hash:111",
        "outpost_part2.vpk",
        Some("Outpost Part 2"),
        None,
        &[],
        &[],
    );
    seed_local_addon(
        &db,
        "hash:222",
        "outpost_part2_dana.vpk",
        Some("Outpost Part 2"),
        Some("Dana"),
        &[],
        &[],
    );
    seed_ws_addon(
        &db,
        701,
        "[701] Outpost_Part1.vpk",
        Some("Outpost Part 1"),
        Some("Mapper"),
        &["Campaign", "Map"],
        &["op_m1"],
    );
    seed_ws_creator(
        &db,
        701,
        "Outpost Part 1",
        "76561198000000111",
        "Mapper",
        &["Campaigns"],
        &[],
    );

    // CJK-adjacent V1/V2 releases ("南宁V1" vs "南宁V2") with identical addonversion stay separate
    for (id, fname, title) in [
        ("hash:nn_v1_p1", "nnv1_1.vpk", "南宁V1 Part 1"),
        ("hash:nn_v1_p2", "nnv1_2.vpk", "南宁V1 Part 2"),
        ("hash:nn_v2_p1", "nnv2_1.vpk", "南宁V2 Part 1"),
        ("hash:nn_v2_p2", "nnv2_2.vpk", "南宁V2 Part 2"),
    ] {
        let is_p1 = id.ends_with("p1");
        seed_local_addon(
            &db,
            id,
            fname,
            Some(title),
            Some("NNMapper"),
            if is_p1 { &["Campaign", "Map"] } else { &[] },
            if is_p1 { &["nn_m1"] } else { &[] },
        );
    }

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 3);
    let outpost = bundles
        .iter()
        .find(|b| b.name == "Outpost")
        .expect("Outpost bundle");
    assert_eq!(
        outpost.member_addon_ids,
        vec![AddonId("ws:701".into()), AddonId("hash:111".into())]
    );
    let nn_bundles: Vec<_> = bundles.iter().filter(|b| b.name == "南宁").collect();
    assert_eq!(nn_bundles.len(), 2);
}

#[test]
fn cross_dimension_and_steam_wildcards_are_strictly_permutation_invariant() {
    for swap_ids in [false, true] {
        let pick = |normal: &'static str, swapped: &'static str| {
            if swap_ids {
                swapped
            } else {
                normal
            }
        };
        let db = LocalDb::open_in_memory().unwrap();

        // 8A: Cross-dimension partial wildcards (author-only Part 2 vs two authorless explicit releases)
        seed_local_addon(
            &db,
            "hash:8a_auth_p2",
            "alpha_p2.vpk",
            Some("AlphaBase Part 2"),
            Some("Mapper"),
            &[],
            &[],
        );
        seed_local_addon(
            &db,
            pick("ahash:100", "zhash:900"),
            "alpha_v1_p1.vpk",
            Some("AlphaBase v1 Part 1"),
            None,
            &["Campaign", "Map"],
            &["ab_m1"],
        );
        seed_local_addon(
            &db,
            pick("zhash:900", "ahash:100"),
            "alpha_v2_p1.vpk",
            Some("AlphaBase v2 Part 1"),
            None,
            &["Campaign", "Map"],
            &["ab_m2"],
        );

        // Symmetric 8A: Release-only Part 2 vs two release-less distinct authors
        seed_local_addon(
            &db,
            "hash:sym_rel_p2",
            "beta_v1_p2.vpk",
            Some("BetaRidge v1 Part 2"),
            None,
            &[],
            &[],
        );
        seed_local_addon(
            &db,
            pick("ahash:beta_alice", "zhash:beta_alice"),
            "beta_alice_p1.vpk",
            Some("BetaRidge Part 1"),
            Some("Alice"),
            &["Campaign", "Map"],
            &["br_m1"],
        );
        seed_local_addon(
            &db,
            pick("zhash:beta_bob", "ahash:beta_bob"),
            "beta_bob_p1.vpk",
            Some("BetaRidge Part 1"),
            Some("Bob"),
            &["Campaign", "Map"],
            &["br_m2"],
        );

        // 8B-1: Nameless SteamID-only Workshop Part 1 vs two distinct named local parts
        seed_ws_addon(
            &db,
            801,
            "[801] gamma_p1.vpk",
            Some("GammaPort Part 1"),
            None,
            &["Campaign", "Map"],
            &["gp_m1"],
        );
        seed_ws(
            &db,
            801,
            "GammaPort Part 1",
            "76561198000000801",
            &["Campaigns"],
            &[],
        );
        seed_local_addon(
            &db,
            pick("ahash:gamma_alice", "zhash:gamma_alice"),
            "gamma_alice_p2.vpk",
            Some("GammaPort Part 2"),
            Some("Alice"),
            &[],
            &[],
        );
        seed_local_addon(
            &db,
            pick("zhash:gamma_bob", "ahash:gamma_bob"),
            "gamma_bob_p3.vpk",
            Some("GammaPort Part 3"),
            Some("Bob"),
            &[],
            &[],
        );

        // 8B-2: Local named Part 1 ("ahash:..." < "ws:...") must NEVER steal ws_902_p2 from its SteamID sibling ws_901_p1
        seed_local_addon(
            &db,
            pick("ahash:delta_alice_p1", "zhash:delta_alice_p1"),
            "delta_alice_p1.vpk",
            Some("DeltaKeep Part 1"),
            Some("Alice"),
            &["Campaign", "Map"],
            &["dk_m1"],
        );
        seed_ws_addon(
            &db,
            901,
            "[901] delta_p1.vpk",
            Some("DeltaKeep Part 1"),
            None,
            &["Campaign", "Map"],
            &["dk_m1"],
        );
        seed_ws_addon(
            &db,
            902,
            "[902] delta_p2.vpk",
            Some("DeltaKeep Part 2"),
            None,
            &[],
            &[],
        );
        seed_ws(
            &db,
            901,
            "DeltaKeep Part 1",
            "76561198000000900",
            &["Campaigns"],
            &[],
        );
        seed_ws(&db, 902, "DeltaKeep Part 2", "76561198000000900", &[], &[]);

        // 8C: Authorless Part 1 wildcard never steals Part 2 from Mapper Part 1, and competing Part 2 wildcards do not arbitrarily tie-break
        seed_ws_addon(
            &db,
            951,
            "[951] echo_p1.vpk",
            Some("EchoVale Part 1"),
            Some("Mapper"),
            &["Campaign", "Map"],
            &["ev_m1"],
        );
        seed_local_addon(
            &db,
            pick("ahash:echo_wild_p1", "zhash:echo_wild_p1"),
            "echo_wild_p1.vpk",
            Some("EchoVale Part 1"),
            None,
            &["Campaign", "Map"],
            &["ev_m1"],
        );
        let echo_p2_id = pick("zhash:echo_wild_p2", "ahash:echo_wild_p2");
        seed_local_addon(
            &db,
            echo_p2_id,
            "echo_wild_p2.vpk",
            Some("EchoVale Part 2"),
            None,
            &[],
            &[],
        );

        seed_ws_addon(
            &db,
            961,
            "[961] foxtrot_p1.vpk",
            Some("FoxtrotRun Part 1"),
            Some("Mapper"),
            &["Campaign", "Map"],
            &["fr_m1"],
        );
        seed_local_addon(
            &db,
            pick("ahash:foxtrot_p2_a", "zhash:foxtrot_p2_a"),
            "foxtrot_p2_a.vpk",
            Some("FoxtrotRun Part 2"),
            None,
            &[],
            &[],
        );
        seed_local_addon(
            &db,
            pick("zhash:foxtrot_p2_b", "ahash:foxtrot_p2_b"),
            "foxtrot_p2_b.vpk",
            Some("FoxtrotRun Part 2"),
            None,
            &[],
            &[],
        );

        let bundles = rebuild_auto_bundles(&db).unwrap();
        // Only DeltaKeep ([ws:901, ws:902]) and EchoVale ([ws:951, echo_p2_id]) should bundle!
        assert_eq!(bundles.len(), 2, "swap_ids={swap_ids}: {bundles:?}");
        let delta = bundles
            .iter()
            .find(|b| b.name == "DeltaKeep")
            .expect("DeltaKeep bundle");
        assert_eq!(
            delta.member_addon_ids,
            vec![AddonId("ws:901".into()), AddonId("ws:902".into())]
        );
        let echo = bundles
            .iter()
            .find(|b| b.name == "EchoVale")
            .expect("EchoVale bundle");
        assert_eq!(
            echo.member_addon_ids,
            vec![AddonId("ws:951".into()), AddonId(echo_p2_id.into())]
        );
    }
}
