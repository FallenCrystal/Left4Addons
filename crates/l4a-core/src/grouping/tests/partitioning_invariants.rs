use super::{assert_bundle, ids, TestDb, CAMP, CAMP_MAP, CREATOR_1, NONE};
use crate::grouping::rebuild_auto_bundles;
use l4a_protocol::AddonId;

#[test]
fn assigns_local_parts_to_a_matching_workshop_release() {
    let db = TestDb::new();
    for (wid, title) in [
        (601, "City Escape v1 Part 1"),
        (602, "City Escape v2 Part 1"),
    ] {
        db.ws(
            wid,
            &format!("{wid}.vpk"),
            title,
            "Mapper",
            CAMP,
            &["ce_first"],
        );
        db.snap0(wid, title, CREATOR_1);
    }
    for (id, file, title) in [
        ("hash:v1", "archive.vpk", "City Escape v1 Part 2"),
        ("hash:ambiguous", "misc.vpk", "City Escape Part 3"),
    ] {
        db.part(id, file, title, "Mapper");
    }

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 1);
    assert_eq!(bundles[0].member_addon_ids, ids(&["ws:601", "hash:v1"]));
}

#[test]
fn enforces_author_compatibility_with_single_steam_id_and_disjoint_bundle_membership() {
    let db = TestDb::new();

    // Workshop Outpost Part 1 by Mapper (with Steam ID) + Local Outpost Part 2 by Dana (no Steam ID) -> must NOT bundle!
    db.ws_camp(
        701,
        "[701] Outpost_Part1.vpk",
        "Outpost Part 1",
        "Mapper",
        "op_m1",
    );
    db.snap_creator(
        701,
        "Outpost Part 1",
        "76561198000000111",
        "Mapper",
        &["Campaigns"],
        &[],
    );
    db.part(
        "hash:702",
        "outpost_part2_dana.vpk",
        "Outpost Part 2",
        "Dana",
    );
    assert!(rebuild_auto_bundles(&db).unwrap().is_empty());

    // Adding Mapper's local Part 2 groups ONLY Mapper's parts while keeping Dana's separate
    db.part(
        "hash:703",
        "outpost_part2_mapper.vpk",
        "Outpost Part 2",
        "Mapper",
    );
    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 1);
    assert_eq!(bundles[0].member_addon_ids, ids(&["ws:701", "hash:703"]));

    // VPK with distinct AddonInfo ("Alpha Valley") and Workshop ("Beta Ridge") roots must never appear in two bundles
    let db2 = TestDb::new();
    db2.ws_camp(801, "801.vpk", "Alpha Valley", "DualAuthor", "av_m1");
    db2.snap_creator(
        801,
        "Beta Ridge",
        "76561198000000222",
        "DualAuthor",
        &["Campaigns"],
        &[],
    );
    db2.part(
        "hash:802",
        "alpha_p2.vpk",
        "Alpha Valley Part 2",
        "DualAuthor",
    );
    db2.camp(
        "hash:803",
        "beta_p1.vpk",
        "Beta Ridge Part 1",
        "DualAuthor",
        "br_m1",
    );
    db2.part("hash:804", "beta_p2.vpk", "Beta Ridge Part 2", "DualAuthor");

    let bundles2 = rebuild_auto_bundles(&db2).unwrap();
    let owners = bundles2
        .iter()
        .filter(|b| b.member_addon_ids.contains(&AddonId("ws:801".into())))
        .count();
    assert_eq!(owners, 1);
}

#[test]
fn separates_underscore_fix_patches_campaign_releases_chinese_bufen_and_huge_asset_ranks() {
    let db = TestDb::new();

    // 1. Underscore-delimited standalone fix (`river_run_texture_fix.vpk`) copying campaign AddonInfo title
    db.camp(
        "hash:rr1",
        "river_run_part1.vpk",
        "River Run Part 1",
        "RiverDev",
        "rr_m1",
    );
    db.part(
        "hash:rr2",
        "river_run_part2.vpk",
        "River Run Part 2",
        "RiverDev",
    );
    db.local(
        "hash:rr_fix",
        "river_run_texture_fix.vpk",
        "River Run",
        "RiverDev",
        CAMP,
        NONE,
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
        db.local_ver(
            id,
            fname,
            title,
            "CitadelTeam",
            Some(ver),
            if is_p1 { CAMP_MAP } else { NONE },
            if is_p1 { &["ct_m1"] } else { NONE },
        );
    }

    // 3. Full two-character Chinese suffix `第1部分` / `第2部分` + huge u32::MAX asset suffix
    db.camp(
        "hash:yz1",
        "alpha_pack.vpk",
        "远征 第1部分",
        "CNMapper",
        "yz_m1",
    );
    db.part("hash:yz2", "beta_pack.vpk", "远征 第2部分", "CNMapper");
    db.part(
        "hash:yz_tex",
        "gamma_pack.vpk",
        "远征 Textures 4294967295",
        "CNMapper",
    );

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 4);
    assert_bundle(&bundles, "River Run", &["hash:rr1", "hash:rr2"]);
    let citadel_bundles: Vec<_> = bundles.iter().filter(|b| b.name == "Citadel").collect();
    assert_eq!(citadel_bundles.len(), 2);
    assert!(citadel_bundles
        .iter()
        .all(|b| b.member_addon_ids.len() == 2));
    assert_bundle(&bundles, "远征", &["hash:yz1", "hash:yz2", "hash:yz_tex"]);
}

#[test]
fn wildcard_clustering_is_order_independent_and_cjk_versions_stay_separate() {
    let db = TestDb::new();

    // hash:111 (authorless Part 2) sorts BEFORE hash:222 (Dana Part 2) and ws:701 (Mapper Part 1):
    // must still attach hash:111 to Mapper's Part 1 instead of being stolen by Dana!
    db.part("hash:111", "outpost_part2.vpk", "Outpost Part 2", "");
    db.part(
        "hash:222",
        "outpost_part2_dana.vpk",
        "Outpost Part 2",
        "Dana",
    );
    db.ws_camp(
        701,
        "[701] Outpost_Part1.vpk",
        "Outpost Part 1",
        "Mapper",
        "op_m1",
    );
    db.snap_creator(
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
        if id.ends_with("p1") {
            db.camp(id, fname, title, "NNMapper", "nn_m1");
        } else {
            db.part(id, fname, title, "NNMapper");
        }
    }

    let bundles = rebuild_auto_bundles(&db).unwrap();
    assert_eq!(bundles.len(), 3);
    assert_bundle(&bundles, "Outpost", &["ws:701", "hash:111"]);
    let nn_bundles: Vec<_> = bundles.iter().filter(|b| b.name == "南宁").collect();
    assert_eq!(nn_bundles.len(), 2);
}

#[test]
fn cross_dimension_and_steam_wildcards_are_strictly_permutation_invariant() {
    for swap_ids in [false, true] {
        let pick = |a: &'static str, b: &'static str| if swap_ids { b } else { a };
        let db = TestDb::new();

        // 8A: Cross-dimension partial wildcards (author-only Part 2 vs two authorless explicit releases)
        db.part(
            "hash:8a_auth_p2",
            "alpha_p2.vpk",
            "AlphaBase Part 2",
            "Mapper",
        );
        let (a1, a2) = (
            pick("ahash:100", "zhash:900"),
            pick("zhash:900", "ahash:100"),
        );
        db.camp(a1, "alpha_v1_p1.vpk", "AlphaBase v1 Part 1", "", "ab_m1");
        db.camp(a2, "alpha_v2_p1.vpk", "AlphaBase v2 Part 1", "", "ab_m2");

        // Symmetric 8A: Release-only Part 2 vs two release-less distinct authors
        db.part(
            "hash:sym_rel_p2",
            "beta_v1_p2.vpk",
            "BetaRidge v1 Part 2",
            "",
        );
        let (ba, bb) = (
            pick("ahash:beta_alice", "zhash:beta_alice"),
            pick("zhash:beta_bob", "ahash:beta_bob"),
        );
        db.camp(
            ba,
            "beta_alice_p1.vpk",
            "BetaRidge Part 1",
            "Alice",
            "br_m1",
        );
        db.camp(bb, "beta_bob_p1.vpk", "BetaRidge Part 1", "Bob", "br_m2");

        // 8B-1: Nameless SteamID-only Workshop Part 1 vs two distinct named local parts
        db.ws_camp(801, "[801] gamma_p1.vpk", "GammaPort Part 1", "", "gp_m1");
        db.snap(
            801,
            "GammaPort Part 1",
            "76561198000000801",
            &["Campaigns"],
            &[],
        );
        let (ga, gb) = (
            pick("ahash:gamma_alice", "zhash:gamma_alice"),
            pick("zhash:gamma_bob", "ahash:gamma_bob"),
        );
        db.part(ga, "gamma_alice_p2.vpk", "GammaPort Part 2", "Alice");
        db.part(gb, "gamma_bob_p3.vpk", "GammaPort Part 3", "Bob");

        // 8B-2: Local named Part 1 ("ahash:..." < "ws:...") must NEVER steal ws_902_p2 from its SteamID sibling ws_901_p1
        let da = pick("ahash:delta_alice_p1", "zhash:delta_alice_p1");
        db.camp(
            da,
            "delta_alice_p1.vpk",
            "DeltaKeep Part 1",
            "Alice",
            "dk_m1",
        );
        db.ws_camp(901, "[901] delta_p1.vpk", "DeltaKeep Part 1", "", "dk_m1");
        db.ws_part(902, "[902] delta_p2.vpk", "DeltaKeep Part 2", "");
        db.snap(
            901,
            "DeltaKeep Part 1",
            "76561198000000900",
            &["Campaigns"],
            &[],
        );
        db.snap0(902, "DeltaKeep Part 2", "76561198000000900");

        // 8C: Authorless Part 1 wildcard never steals Part 2 from Mapper Part 1, and competing Part 2 wildcards do not arbitrarily tie-break
        db.ws_camp(
            951,
            "[951] echo_p1.vpk",
            "EchoVale Part 1",
            "Mapper",
            "ev_m1",
        );
        let ep1 = pick("ahash:echo_wild_p1", "zhash:echo_wild_p1");
        db.camp(ep1, "echo_wild_p1.vpk", "EchoVale Part 1", "", "ev_m1");
        let echo_p2_id = pick("zhash:echo_wild_p2", "ahash:echo_wild_p2");
        db.part(echo_p2_id, "echo_wild_p2.vpk", "EchoVale Part 2", "");

        db.ws_camp(
            961,
            "[961] foxtrot_p1.vpk",
            "FoxtrotRun Part 1",
            "Mapper",
            "fr_m1",
        );
        let (fa, fb) = (
            pick("ahash:foxtrot_p2_a", "zhash:foxtrot_p2_a"),
            pick("zhash:foxtrot_p2_b", "ahash:foxtrot_p2_b"),
        );
        db.part(fa, "foxtrot_p2_a.vpk", "FoxtrotRun Part 2", "");
        db.part(fb, "foxtrot_p2_b.vpk", "FoxtrotRun Part 2", "");

        let bundles = rebuild_auto_bundles(&db).unwrap();
        // Only DeltaKeep ([ws:901, ws:902]) and EchoVale ([ws:951, echo_p2_id]) should bundle!
        assert_eq!(bundles.len(), 2, "swap_ids={swap_ids}: {bundles:?}");
        assert_bundle(&bundles, "DeltaKeep", &["ws:901", "ws:902"]);
        assert_bundle(&bundles, "EchoVale", &["ws:951", echo_p2_id]);
    }
}
