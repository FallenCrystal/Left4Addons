mod support;

use l4a_core::game::mock::MockHookCall;
use l4a_core::game::GameHookBridge;
use l4a_protocol::{
    AddonDirType, AddonId, FolderMode, GameSessionPhase, HotplugMapState, InstallState,
    LaunchGameRequest, SaveFolderRequest, WorkshopId,
};
use l4a_vpk::{generate_dummy_vpk, DummySpec};
use std::fs;
use support::game::{write_custom_vpk, HotplugTestEnv};

fn ws_id(id: u64) -> AddonId {
    AddonId::from_workshop_id(WorkshopId(id))
}

fn env_no_inherit(hotplug: bool) -> HotplugTestEnv {
    HotplugTestEnv::with_hotplug(hotplug).with_cfg(|c| c.inherit_steam_launch_args = false)
}

fn assert_addonlist(env: &HotplugTestEnv, expected: &[(&str, bool)]) {
    let want: Vec<(String, bool)> = expected.iter().map(|(k, v)| ((*k).into(), *v)).collect();
    assert_eq!(env.addonlist_entries(), want);
}

fn last_apply(env: &HotplugTestEnv) -> (Vec<String>, Vec<String>, Vec<String>, bool, bool) {
    env.hook
        .calls()
        .into_iter()
        .find_map(|c| match c {
            MockHookCall::ApplyHotplug {
                unmount_vpks,
                mount_vpks,
                desired_enabled_addon_vpks,
                hints,
                ..
            } => Some((
                unmount_vpks,
                mount_vpks,
                desired_enabled_addon_vpks,
                hints.has_materials,
                hints.has_sounds,
            )),
            _ => None,
        })
        .expect("expected ApplyHotplug call")
}

#[test]
fn custom_load_order_syncs_addonlist_without_hotplug_preserves_flags_unpacked_and_sinks_dummies() {
    let env = env_no_inherit(false);
    let alpha = env.skin("[1001] Alpha.vpk", "Alpha Skin");
    env.skin_flags("[1002] Beta.vpk", "Beta Sound", false, true, false);
    write_custom_vpk(
        &env.workshop("1003.vpk"),
        "Gamma HUD",
        None,
        true,
        false,
        false,
    );
    generate_dummy_vpk(
        &alpha,
        env.workshop("1001.vpk"),
        &DummySpec {
            workshop_id: WorkshopId(1001),
            original_hash: "deadbeef".into(),
            original_size: fs::metadata(&alpha).unwrap().len(),
            original_time_updated: Some(1234),
        },
    )
    .unwrap();

    // Pre-populate addonlist.txt with an unpacked directory, an in-game unchecked entry ("0"),
    // and the dummy sitting above everything else.
    env.write_addonlist(&[
        ("workshop\\1001.vpk", true),
        ("unpacked_local_mod", true),
        ("[1001] Alpha.vpk", true),
        ("[1002] Beta.vpk", false),
        ("workshop\\1003.vpk", true),
    ]);

    let initial = env.scan();
    assert!(!initial.load_priority.custom_order_active && initial.load_priority.addonlist_found);
    assert!(!initial.load_priority.addonlist_out_of_sync);
    assert_eq!(
        initial.load_priority.addonlist_disabled_addon_ids,
        vec![ws_id(1002)]
    );

    // Apply custom load priority: 1003 (workshop) > 1002 (loading, in-game "0") > 1001 (loading).
    let custom_order = vec![ws_id(1003), ws_id(1002), ws_id(1001)];
    let report = env.set_order(&custom_order);
    assert_eq!(report.ordered_count, 3);
    assert!(report.addonlist_synced && !report.applied_live && !report.requires_restart);
    assert!(report.warnings.is_empty());

    assert_addonlist(
        &env,
        &[
            ("workshop\\1003.vpk", true),
            ("[1002] Beta.vpk", false),
            ("[1001] Alpha.vpk", true),
            ("unpacked_local_mod", true),
            ("workshop\\1001.vpk", true),
        ],
    );

    let after = env.snap();
    assert!(after.load_priority.custom_order_active && !after.load_priority.addonlist_out_of_sync);
    assert_eq!(after.load_priority.ordered_addon_ids, custom_order);
}

#[test]
fn load_order_persists_across_toggle_rename_move_profile_folder_and_hash_migration() {
    let env = env_no_inherit(false);
    env.skin("[2001] First.vpk", "First");
    env.skin("[2002] Second.vpk", "Second");
    let local_path = env.skin_flags("custom_local.vpk", "Local Mod", false, true, false);

    let snap = env.scan();
    let local_id = snap
        .addons
        .iter()
        .find(|a| a.workshop_id.is_none())
        .unwrap()
        .id
        .clone();
    let (id_a, id_b) = (ws_id(2001), ws_id(2002));
    let engine = env.engine();

    // Set priority: Local Mod (#1) > Second (#2) > First (#3)
    env.set_order(&[local_id.clone(), id_b.clone(), id_a.clone()]);

    // 1. Disable & re-enable Second: must stay above First in addonlist.txt.
    env.toggle_one(&id_b, false);
    assert_addonlist(
        &env,
        &[("custom_local.vpk", true), ("[2001] First.vpk", true)],
    );
    env.toggle_one(&id_b, true);
    assert_addonlist(
        &env,
        &[
            ("custom_local.vpk", true),
            ("[2002] Second.vpk", true),
            ("[2001] First.vpk", true),
        ],
    );

    // 2. Rename Second: priority must follow its AddonId!
    env.rename(&id_b, "[2002] Second_Renamed.vpk");
    assert_addonlist(
        &env,
        &[
            ("custom_local.vpk", true),
            ("[2002] Second_Renamed.vpk", true),
            ("[2001] First.vpk", true),
        ],
    );

    // 3. Move First to workshop dir: priority stays Local > Second > First (workshop\2001.vpk).
    engine
        .move_addons(std::slice::from_ref(&id_a), AddonDirType::Workshop)
        .unwrap();
    assert_addonlist(
        &env,
        &[
            ("custom_local.vpk", true),
            ("[2002] Second_Renamed.vpk", true),
            ("workshop\\2001.vpk", true),
        ],
    );

    // 4. Folder toggle & Profile apply preserve custom load order.
    let folder = engine
        .save_folder(SaveFolderRequest {
            id: None,
            parent_id: None,
            name: "Group".into(),
            mode: FolderMode::Normal,
            color: None,
            note: String::new(),
            sort_order: None,
        })
        .unwrap();
    engine
        .set_folder_addons(&folder.id, &[id_b.clone(), local_id.clone()])
        .unwrap();
    engine.toggle_folder(&folder.id, false).unwrap();
    engine.toggle_folder(&folder.id, true).unwrap();
    assert_eq!(env.addonlist_entries()[0].0, "custom_local.vpk");
    assert_eq!(env.addonlist_entries()[1].0, "[2002] Second_Renamed.vpk");

    let profile = env.save_profile("p-all", "All", vec![id_b.clone(), local_id.clone()]);
    engine.apply_profile(&profile.id).unwrap();
    assert_eq!(env.addonlist_entries()[0].0, "custom_local.vpk");
    assert_eq!(env.addonlist_entries()[1].0, "[2002] Second_Renamed.vpk");

    // 5. Modify non-Workshop local VPK in-place -> scanner migrates hash: ID in addon_load_order!
    write_custom_vpk(&local_path, "Local Mod v2", None, true, true, false);
    let rescanned = env.scan();
    let new_local_id = rescanned
        .addons
        .iter()
        .find(|a| a.workshop_id.is_none() && a.install_state == InstallState::Installed)
        .unwrap()
        .id
        .clone();
    assert_ne!(new_local_id, local_id);
    assert_eq!(rescanned.load_priority.ordered_addon_ids[0], new_local_id);
    assert_eq!(rescanned.load_priority.ordered_addon_ids[1], id_b);
    let migrated_folder = rescanned
        .folders
        .iter()
        .find(|f| f.id == folder.id)
        .unwrap();
    assert!(migrated_folder.addon_ids.contains(&new_local_id));
    assert!(!migrated_folder.addon_ids.contains(&local_id));
}

#[tokio::test]
async fn detects_external_addonlist_drift_imports_resets_and_presyncs_on_launch() {
    let env = env_no_inherit(false);
    env.skin("[3001] One.vpk", "One");
    env.skin("[3002] Two.vpk", "Two");
    env.scan();

    let (id1, id2) = (ws_id(3001), ws_id(3002));
    env.set_order(&[id2.clone(), id1.clone()]);
    assert!(!env.snap().load_priority.addonlist_out_of_sync);

    // External edit reverses addonlist.txt -> out_of_sync becomes true.
    env.write_addonlist(&[("[3001] One.vpk", true), ("[3002] Two.vpk", true)]);
    assert!(env.snap().load_priority.addonlist_out_of_sync);

    // Launching game pre-syncs addonlist.txt back to saved custom order [id2, id1]!
    env.engine()
        .launch_game(LaunchGameRequest::default())
        .await
        .unwrap();
    assert_addonlist(&env, &[("[3002] Two.vpk", true), ("[3001] One.vpk", true)]);
    assert!(env
        .hook
        .calls()
        .iter()
        .any(|c| matches!(c, MockHookCall::SpawnGame { .. })));

    // While running unhooked (RunningSecured), set_addon_load_order updates addonlist.txt & sets requires_restart.
    env.secured(9001);
    let restart_report = env.set_order(&[id2, id1]);
    assert!(
        restart_report.addonlist_synced
            && !restart_report.applied_live
            && restart_report.requires_restart
    );

    // Reset clears custom_order_active.
    let reset = env.engine().reset_addon_load_order().unwrap();
    assert!(!reset.custom_order_active && !reset.addonlist_out_of_sync);
}

#[tokio::test]
async fn hotplug_main_menu_and_in_game_reorder_reloads_only_inverted_vpks_and_respects_policies() {
    let env = env_no_inherit(true);
    let mat_a = env.skin("[4001] SkinA.vpk", "Skin A");
    let mat_b = env.skin("[4002] SkinB.vpk", "Skin B");
    let snd_c = env.skin_flags("[4003] SoundC.vpk", "Sound C", false, true, false);
    let map_other = env.campaign("[4004] OtherMap.vpk", "Other Campaign", "c99m1_other");
    let pak01 = env.mod_dir.join("pak01_dir.vpk");
    let [mat_a_s, mat_b_s, snd_c_s, map_other_s, pak01_s] =
        [&mat_a, &mat_b, &snd_c, &map_other, &pak01].map(|p| p.to_string_lossy().into_owned());

    // Mount in initial order: SkinA (#1), SkinB (#2), SoundC (#3), OtherMap (#4), pak01_dir.vpk.
    env.insecure(4242)
        .mount_all(&[&pak01, &map_other, &snd_c, &mat_b, &mat_a]);
    env.scan();
    env.engine().attach_game_hook().await.unwrap();
    env.hook.clear_calls();

    let (id_a, id_b, id_c, id_map) = (ws_id(4001), ws_id(4002), ws_id(4003), ws_id(4004));

    // 1. Main Menu: swap SkinB above SkinA, leaving SoundC and OtherMap untouched.
    let report = env.set_order(&[id_b.clone(), id_a.clone(), id_c.clone(), id_map.clone()]);
    assert!(report.addonlist_synced && report.applied_live && !report.requires_restart);
    let (unmount, mount, desired, has_mat, has_snd) = last_apply(&env);
    assert!(unmount.is_empty(), "reorder should not unmount VPKs");
    // Only SkinB and SkinA inverted -> SoundC & OtherMap are NOT in mount_vpks and sound hint is false!
    assert_eq!(mount, vec![mat_b_s.clone(), mat_a_s.clone()]);
    assert_eq!(
        desired,
        vec![
            mat_b_s.clone(),
            mat_a_s.clone(),
            snd_c_s.clone(),
            map_other_s.clone()
        ]
    );
    assert!(has_mat && !has_snd);
    assert_eq!(env.mounted()[..2], [mat_b_s.clone(), mat_a_s.clone()]);

    // 2. In-Game on official map (`c1m1_hotel`): L4D2's ShouldLoadAddons places non-active
    // campaigns behind `pak01_dir.vpk` (tail-mounted). Reordering OtherMap to #1 while swapping
    // SkinA above SkinB must ONLY live-reorder [SkinA, SkinB] at HEAD without leaking OtherMap
    // ahead of `pak01_dir.vpk` or reloading SoundC, while still persisting desired order.
    env.hook
        .unmount_vpks(
            4242,
            std::slice::from_ref(&map_other_s),
            &HotplugMapState {
                phase: GameSessionPhase::MainMenu,
                level_name_short: String::new(),
                game_mode: None,
            },
        )
        .unwrap();
    env.mount_tail(&[&map_other]);
    env.in_game(true, "c1m1_hotel");
    env.hook.clear_calls();
    let in_game_report = env.set_order(&[id_map.clone(), id_a.clone(), id_b.clone(), id_c.clone()]);
    assert!(in_game_report.addonlist_synced && in_game_report.applied_live);
    let (_, mount2, desired2, has_mat2, has_snd2) = last_apply(&env);
    assert_eq!(mount2, vec![mat_a_s.clone(), mat_b_s.clone()]);
    assert_eq!(
        desired2,
        vec![
            map_other_s.clone(),
            mat_a_s.clone(),
            mat_b_s.clone(),
            snd_c_s
        ]
    );
    assert!(has_mat2 && !has_snd2);

    let mounted_in_game = env.mounted();
    let pak_idx = mounted_in_game
        .iter()
        .position(|p| p == &pak01_s)
        .expect("pak01_dir.vpk mounted");
    let other_idx = mounted_in_game
        .iter()
        .position(|p| p == &map_other_s)
        .expect("OtherMap tail-mounted");
    assert!(
        other_idx > pak_idx,
        "non-active campaign must stay behind pak01_dir.vpk during official map reorder"
    );
    assert_eq!(mounted_in_game[..2], [mat_a_s.clone(), mat_b_s.clone()]);

    // 3. In-Game on restricted Versus server (sv_pure 1): live mount deferred with restriction warning.
    env.server_policy(1, true, "versus");
    env.hook.clear_calls();
    let restricted_report = env.set_order(&[id_b, id_a, id_c, id_map]);
    assert!(restricted_report.addonlist_synced && !restricted_report.applied_live);
    assert!(restricted_report
        .warnings
        .iter()
        .any(|w| w.contains("serverRestricted")));
    assert_eq!(env.mounted()[0], mat_a_s);

    // 4. Back at Main Menu: sync_game_hotplug(false) detects priority inversion and fixes mounted order.
    env.main_menu();
    env.hook.clear_calls();
    assert!(env.sync(false).await.applied);
    assert_eq!(env.mounted()[..2], [mat_b_s, mat_a_s]);
}

#[tokio::test]
async fn fail_closed_addonlist_empty_head_restricted_delete_cleanup_and_missing_import() {
    let env = env_no_inherit(true);
    let a = env.skin("[5001] Alpha.vpk", "Alpha");
    let b = env.skin("[5002] Beta.vpk", "Beta");
    let pak01 = env.mod_dir.join("pak01_dir.vpk");
    let (a_str, b_str) = (
        a.to_string_lossy().into_owned(),
        b.to_string_lossy().into_owned(),
    );
    env.scan();
    let (id_a, id_b, ghost_id) = (ws_id(5001), ws_id(5002), ws_id(999999));

    // 1. Unknown addon IDs are filtered out; empty order does not claim requires_restart while unhooked.
    let _ = fs::remove_file(&env.addonlist_path);
    env.secured(5150);
    let empty_report = env.set_order(std::slice::from_ref(&ghost_id));
    assert_eq!(empty_report.ordered_count, 0);
    assert!(!empty_report.requires_restart && !env.snap().load_priority.custom_order_active);

    // 3. Corrupted non-UTF8 addonlist.txt with attached hook fails closed (no ApplyHotplug RPC!).
    env.insecure(5151).mount_all(&[&pak01, &b, &a]);
    env.engine().attach_game_hook().await.unwrap();
    fs::write(&env.addonlist_path, [0xFF, 0xFE, 0x00, 0x81, 0xFE, 0x80]).unwrap();
    env.hook.clear_calls();

    let fail_report = env.set_order(&[id_b.clone(), id_a.clone()]);
    assert!(!fail_report.addonlist_synced && !fail_report.applied_live);
    assert!(fail_report
        .warnings
        .iter()
        .any(|w| w == "game.errors.addonlistSyncFailed"));
    assert!(
        !env.has_apply_call(|_, _, _, _, _| true),
        "must fail closed and skip ApplyHotplug when addonlist.txt fails to decode/write"
    );

    // 4. Restricted Versus server with realistic empty HEAD (ShouldLoadAddons(1, ...) unmounted
    // third-party addons) still notifies hook so desired_enabled_addon_vpks & dirty_in_game update.
    env.write_addonlist(&[("[5001] Alpha.vpk", true), ("[5002] Beta.vpk", true)]);
    env.hook
        .unmount_vpks(
            5151,
            &[a_str.clone(), b_str.clone()],
            &HotplugMapState {
                phase: GameSessionPhase::MainMenu,
                level_name_short: String::new(),
                game_mode: None,
            },
        )
        .unwrap();
    env.in_game(true, "c1m1_hotel")
        .server_policy(1, true, "versus");
    env.hook.clear_calls();

    let restricted = env.set_order(&[id_b.clone(), id_a.clone()]);
    assert!(restricted.addonlist_synced && !restricted.applied_live);
    assert!(restricted
        .warnings
        .iter()
        .any(|w| w.contains("serverRestricted")));
    assert!(env.hook.snapshot().dirty_in_game);
    let (_, mount, desired, _, _) = last_apply(&env);
    assert!(mount.is_empty());
    assert_eq!(desired, vec![b_str, a_str]);

    // 5. Deleting an addon purges it from addon_load_order cleanly.
    env.offline();
    assert_eq!(env.del(&id_b, true, true).items.len(), 1);
    assert_eq!(env.snap().load_priority.ordered_addon_ids, vec![id_a]);
}
