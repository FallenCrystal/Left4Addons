#[path = "support/game.rs"]
mod game_support;

use game_support::{make_engine_with_hook, setup_fake_game_layout_with_hotplug, write_custom_vpk};
use l4a_core::game::mock::{MockGameHookBridge, MockHookCall};
use l4a_core::game::{DiscoveredGameProcess, GameHookBridge};
use l4a_core::L4aEngine;
use l4a_protocol::{
    AddonDirType, AddonId, AppConfig, FolderMode, GameSessionPhase, HotplugMapState, InstallState,
    LaunchGameRequest, LoadoutProfile, ProfileId, SaveFolderRequest, WorkshopId,
};
use l4a_vpk::{generate_dummy_vpk, AddonListFile, DummySpec};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::tempdir;

fn ws_addon_id(id: u64) -> AddonId {
    AddonId::from_workshop_id(WorkshopId(id))
}

fn setup_fake_game_layout(root: &Path, enable_hotplug: bool) -> (PathBuf, PathBuf, AppConfig) {
    let (exe_path, mod_dir, mut cfg) = setup_fake_game_layout_with_hotplug(root, enable_hotplug);
    cfg.inherit_steam_launch_args = false;
    (exe_path, mod_dir, cfg)
}

fn make_engine(root: &Path, config: AppConfig, hook_bridge: Arc<MockGameHookBridge>) -> L4aEngine {
    make_engine_with_hook(root, config, hook_bridge, Arc::default())
}

#[test]
fn custom_load_order_syncs_addonlist_without_hotplug_preserves_flags_unpacked_and_sinks_dummies() {
    let dir = tempdir().unwrap();
    let (_exe, mod_dir, cfg) = setup_fake_game_layout(dir.path(), false);
    let loading = Path::new(&cfg.loading_dir);
    let workshop = Path::new(&cfg.workshop_dir);
    let addonlist_path = mod_dir.join("addonlist.txt");

    let alpha_path = loading.join("[1001] Alpha.vpk");
    let beta_path = loading.join("[1002] Beta.vpk");
    let gamma_path = workshop.join("1003.vpk");
    let dummy_path = workshop.join("1001.vpk");
    write_custom_vpk(&alpha_path, "Alpha Skin", None, true, false, false);
    write_custom_vpk(&beta_path, "Beta Sound", None, false, true, false);
    write_custom_vpk(&gamma_path, "Gamma HUD", None, true, false, false);
    let alpha_size = fs::metadata(&alpha_path).unwrap().len();
    generate_dummy_vpk(
        &alpha_path,
        &dummy_path,
        &DummySpec {
            workshop_id: WorkshopId(1001),
            original_hash: "deadbeef".into(),
            original_size: alpha_size,
            original_time_updated: Some(1234),
        },
    )
    .unwrap();

    // Pre-populate addonlist.txt with an unpacked directory, an in-game unchecked entry ("0"),
    // and the dummy sitting above everything else.
    fs::write(
        &addonlist_path,
        "\"AddonList\"\n{\n\t\"workshop\\1001.vpk\"\t\"1\"\n\t\"unpacked_local_mod\"\t\"1\"\n\t\"[1001] Alpha.vpk\"\t\"1\"\n\t\"[1002] Beta.vpk\"\t\"0\"\n\t\"workshop\\1003.vpk\"\t\"1\"\n}\n",
    )
    .unwrap();

    let hook = Arc::new(MockGameHookBridge::new());
    let engine = make_engine(dir.path(), cfg, hook);
    let initial = engine.scan().unwrap();
    assert!(!initial.load_priority.custom_order_active);
    assert!(initial.load_priority.addonlist_found);
    assert!(!initial.load_priority.addonlist_out_of_sync);
    assert_eq!(
        initial.load_priority.addonlist_disabled_addon_ids,
        vec![ws_addon_id(1002)]
    );

    // Apply custom load priority: 1003 (workshop) > 1002 (loading, in-game "0") > 1001 (loading).
    let custom_order = vec![ws_addon_id(1003), ws_addon_id(1002), ws_addon_id(1001)];
    let report = engine.set_addon_load_order(&custom_order).unwrap();
    assert_eq!(report.ordered_count, 3);
    assert!(report.addonlist_synced);
    assert!(!report.applied_live);
    assert!(!report.requires_restart);
    assert!(report.warnings.is_empty());

    let parsed = AddonListFile::read(&addonlist_path).unwrap();
    assert_eq!(
        parsed.entries,
        vec![
            ("workshop\\1003.vpk".into(), true),
            ("[1002] Beta.vpk".into(), false),
            ("[1001] Alpha.vpk".into(), true),
            ("unpacked_local_mod".into(), true),
            ("workshop\\1001.vpk".into(), true),
        ]
    );

    let after = engine.snapshot().unwrap();
    assert!(after.load_priority.custom_order_active);
    assert!(!after.load_priority.addonlist_out_of_sync);
    assert_eq!(after.load_priority.ordered_addon_ids, custom_order);
}

#[test]
fn load_order_persists_across_toggle_rename_move_profile_folder_and_hash_migration() {
    let dir = tempdir().unwrap();
    let (_exe, mod_dir, cfg) = setup_fake_game_layout(dir.path(), false);
    let loading = Path::new(&cfg.loading_dir);
    let addonlist_path = mod_dir.join("addonlist.txt");

    let a_path = loading.join("[2001] First.vpk");
    let b_path = loading.join("[2002] Second.vpk");
    let local_path = loading.join("custom_local.vpk");
    write_custom_vpk(&a_path, "First", None, true, false, false);
    write_custom_vpk(&b_path, "Second", None, true, false, false);
    write_custom_vpk(&local_path, "Local Mod", None, false, true, false);

    let hook = Arc::new(MockGameHookBridge::new());
    let engine = make_engine(dir.path(), cfg, hook);
    let snap = engine.scan().unwrap();
    let local_id = snap
        .addons
        .iter()
        .find(|a| a.workshop_id.is_none())
        .unwrap()
        .id
        .clone();

    // Set priority: Local Mod (#1) > Second (#2) > First (#3)
    let id_a = ws_addon_id(2001);
    let id_b = ws_addon_id(2002);
    engine
        .set_addon_load_order(&[local_id.clone(), id_b.clone(), id_a.clone()])
        .unwrap();

    // 1. Disable & re-enable Second: must stay above First in addonlist.txt.
    engine
        .toggle_addons(std::slice::from_ref(&id_b), false, false)
        .unwrap();
    let parsed_disabled = AddonListFile::read(&addonlist_path).unwrap();
    assert_eq!(
        parsed_disabled.entries,
        vec![
            ("custom_local.vpk".into(), true),
            ("[2001] First.vpk".into(), true),
        ]
    );
    engine
        .toggle_addons(std::slice::from_ref(&id_b), true, false)
        .unwrap();
    let parsed_reenabled = AddonListFile::read(&addonlist_path).unwrap();
    assert_eq!(
        parsed_reenabled.entries,
        vec![
            ("custom_local.vpk".into(), true),
            ("[2002] Second.vpk".into(), true),
            ("[2001] First.vpk".into(), true),
        ]
    );

    // 2. Rename Second: priority must follow its AddonId!
    engine
        .apply_renames(&[(id_b.clone(), "[2002] Second_Renamed.vpk".into())])
        .unwrap();
    let parsed_renamed = AddonListFile::read(&addonlist_path).unwrap();
    assert_eq!(
        parsed_renamed.entries,
        vec![
            ("custom_local.vpk".into(), true),
            ("[2002] Second_Renamed.vpk".into(), true),
            ("[2001] First.vpk".into(), true),
        ]
    );

    // 3. Move First to workshop dir: priority stays Local > Second > First (workshop\2001.vpk).
    engine
        .move_addons(std::slice::from_ref(&id_a), AddonDirType::Workshop)
        .unwrap();
    let parsed_moved = AddonListFile::read(&addonlist_path).unwrap();
    assert_eq!(
        parsed_moved.entries,
        vec![
            ("custom_local.vpk".into(), true),
            ("[2002] Second_Renamed.vpk".into(), true),
            ("workshop\\2001.vpk".into(), true),
        ]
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
    let parsed_folder = AddonListFile::read(&addonlist_path).unwrap();
    assert_eq!(parsed_folder.entries[0].0, "custom_local.vpk");
    assert_eq!(parsed_folder.entries[1].0, "[2002] Second_Renamed.vpk");

    let profile_id = ProfileId("p-all".into());
    engine
        .save_profile(LoadoutProfile {
            id: profile_id.clone(),
            name: "All".into(),
            description: String::new(),
            enabled_addon_ids: vec![id_b.clone(), local_id.clone()],
        })
        .unwrap();
    engine.apply_profile(&profile_id).unwrap();
    let parsed_profile = AddonListFile::read(&addonlist_path).unwrap();
    assert_eq!(parsed_profile.entries[0].0, "custom_local.vpk");
    assert_eq!(parsed_profile.entries[1].0, "[2002] Second_Renamed.vpk");

    // 5. Modify non-Workshop local VPK in-place -> scanner migrates hash: ID in addon_load_order!
    write_custom_vpk(&local_path, "Local Mod v2", None, true, true, false);
    let rescanned = engine.scan().unwrap();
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
    let dir = tempdir().unwrap();
    let (exe_path, mod_dir, cfg) = setup_fake_game_layout(dir.path(), false);
    let loading = Path::new(&cfg.loading_dir);
    let addonlist_path = mod_dir.join("addonlist.txt");

    write_custom_vpk(
        &loading.join("[3001] One.vpk"),
        "One",
        None,
        true,
        false,
        false,
    );
    write_custom_vpk(
        &loading.join("[3002] Two.vpk"),
        "Two",
        None,
        true,
        false,
        false,
    );

    let hook = Arc::new(MockGameHookBridge::new());
    let engine = make_engine(dir.path(), cfg, hook.clone());
    engine.scan().unwrap();

    let id1 = ws_addon_id(3001);
    let id2 = ws_addon_id(3002);

    engine
        .set_addon_load_order(&[id2.clone(), id1.clone()])
        .unwrap();
    assert!(
        !engine
            .snapshot()
            .unwrap()
            .load_priority
            .addonlist_out_of_sync
    );

    // External edit reverses addonlist.txt -> out_of_sync becomes true.
    fs::write(
        &addonlist_path,
        "\"AddonList\"\n{\n\t\"[3001] One.vpk\"\t\"1\"\n\t\"[3002] Two.vpk\"\t\"1\"\n}\n",
    )
    .unwrap();
    let drifted = engine.snapshot().unwrap();
    assert!(drifted.load_priority.addonlist_out_of_sync);

    // Launching game pre-syncs addonlist.txt back to saved custom order [id2, id1]!
    engine
        .launch_game(LaunchGameRequest::default())
        .await
        .unwrap();
    let after_launch = AddonListFile::read(&addonlist_path).unwrap();
    assert_eq!(
        after_launch.entries,
        vec![
            ("[3002] Two.vpk".into(), true),
            ("[3001] One.vpk".into(), true),
        ]
    );
    assert!(hook
        .calls()
        .iter()
        .any(|c| matches!(c, MockHookCall::SpawnGame { .. })));

    // External edit again, then import from addonlist.txt adopts [id1, id2].
    fs::write(
        &addonlist_path,
        "\"AddonList\"\n{\n\t\"[3001] One.vpk\"\t\"1\"\n\t\"[3002] Two.vpk\"\t\"1\"\n}\n",
    )
    .unwrap();
    let imported = engine.import_load_order_from_addonlist().unwrap();
    assert!(imported.custom_order_active);
    assert!(!imported.addonlist_out_of_sync);
    assert_eq!(imported.ordered_addon_ids, vec![id1.clone(), id2.clone()]);

    // While running unhooked (RunningSecured), set_addon_load_order updates addonlist.txt & sets requires_restart.
    hook.set_process(DiscoveredGameProcess::SecuredInstance {
        pid: 9001,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
    });
    let restart_report = engine
        .set_addon_load_order(&[id2.clone(), id1.clone()])
        .unwrap();
    assert!(restart_report.addonlist_synced);
    assert!(!restart_report.applied_live);
    assert!(restart_report.requires_restart);

    // Reset clears custom_order_active.
    let reset = engine.reset_addon_load_order().unwrap();
    assert!(!reset.custom_order_active);
    assert!(!reset.addonlist_out_of_sync);
}

#[tokio::test]
async fn hotplug_main_menu_and_in_game_reorder_reloads_only_inverted_vpks_and_respects_policies() {
    let dir = tempdir().unwrap();
    let (exe_path, mod_dir, cfg) = setup_fake_game_layout(dir.path(), true);
    let loading = Path::new(&cfg.loading_dir);

    let mat_a = loading.join("[4001] SkinA.vpk");
    let mat_b = loading.join("[4002] SkinB.vpk");
    let snd_c = loading.join("[4003] SoundC.vpk");
    let map_other = loading.join("[4004] OtherMap.vpk");
    write_custom_vpk(&mat_a, "Skin A", None, true, false, false);
    write_custom_vpk(&mat_b, "Skin B", None, true, false, false);
    write_custom_vpk(&snd_c, "Sound C", None, false, true, false);
    write_custom_vpk(
        &map_other,
        "Other Campaign",
        Some("c99m1_other"),
        true,
        false,
        false,
    );

    let hook = Arc::new(MockGameHookBridge::new());
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 4242,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });
    // Mount in initial order: SkinA (#1), SkinB (#2), SoundC (#3), OtherMap (#4), pak01_dir.vpk.
    let mat_a_s = mat_a.to_string_lossy().into_owned();
    let mat_b_s = mat_b.to_string_lossy().into_owned();
    let snd_c_s = snd_c.to_string_lossy().into_owned();
    let map_other_s = map_other.to_string_lossy().into_owned();
    let pak01 = mod_dir.join("pak01_dir.vpk").to_string_lossy().into_owned();
    hook.mount_and_lock_vpks(&[
        pak01.clone(),
        map_other_s.clone(),
        snd_c_s.clone(),
        mat_b_s.clone(),
        mat_a_s.clone(),
    ]);

    let engine = make_engine(dir.path(), cfg, hook.clone());
    engine.scan().unwrap();
    engine.attach_game_hook().await.unwrap();
    hook.clear_calls();

    let id_a = ws_addon_id(4001);
    let id_b = ws_addon_id(4002);
    let id_c = ws_addon_id(4003);
    let id_map = ws_addon_id(4004);

    // 1. Main Menu: swap SkinB above SkinA, leaving SoundC and OtherMap untouched.
    let report = engine
        .set_addon_load_order(&[id_b.clone(), id_a.clone(), id_c.clone(), id_map.clone()])
        .unwrap();
    assert!(report.addonlist_synced);
    assert!(report.applied_live);
    assert!(!report.requires_restart);

    let calls = hook.calls();
    let apply_call = calls
        .iter()
        .find_map(|c| match c {
            MockHookCall::ApplyHotplug {
                unmount_vpks,
                mount_vpks,
                desired_enabled_addon_vpks,
                hints,
                ..
            } => Some((unmount_vpks, mount_vpks, desired_enabled_addon_vpks, hints)),
            _ => None,
        })
        .expect("expected ApplyHotplug call on main menu reorder");
    assert!(apply_call.0.is_empty(), "reorder should not unmount VPKs");
    // Only SkinB and SkinA inverted -> SoundC & OtherMap are NOT in mount_vpks and sound hint is false!
    assert_eq!(apply_call.1, &vec![mat_b_s.clone(), mat_a_s.clone()]);
    assert_eq!(
        apply_call.2,
        &vec![
            mat_b_s.clone(),
            mat_a_s.clone(),
            snd_c_s.clone(),
            map_other_s.clone()
        ]
    );
    assert!(apply_call.3.has_materials);
    assert!(!apply_call.3.has_sounds);
    assert_eq!(hook.snapshot().mounted_vpks[0], mat_b_s);
    assert_eq!(hook.snapshot().mounted_vpks[1], mat_a_s);

    // 2. In-Game on official map (`c1m1_hotel`): L4D2's ShouldLoadAddons places non-active
    // campaigns behind `pak01_dir.vpk` (tail-mounted). Reordering OtherMap to #1 while swapping
    // SkinA above SkinB must ONLY live-reorder [SkinA, SkinB] at HEAD without leaking OtherMap
    // ahead of `pak01_dir.vpk` or reloading SoundC, while still persisting desired order.
    hook.unmount_vpks(
        4242,
        std::slice::from_ref(&map_other_s),
        &HotplugMapState {
            phase: GameSessionPhase::MainMenu,
            level_name_short: String::new(),
            game_mode: None,
        },
    )
    .unwrap();
    hook.mount_tail_and_lock_vpks(std::slice::from_ref(&map_other_s));
    hook.set_in_game_map(true, true, "c1m1_hotel");
    hook.clear_calls();
    let in_game_report = engine
        .set_addon_load_order(&[id_map.clone(), id_a.clone(), id_b.clone(), id_c.clone()])
        .unwrap();
    assert!(in_game_report.addonlist_synced);
    assert!(in_game_report.applied_live);
    let in_game_calls = hook.calls();
    let in_game_apply = in_game_calls
        .iter()
        .find_map(|c| match c {
            MockHookCall::ApplyHotplug {
                mount_vpks,
                desired_enabled_addon_vpks,
                hints,
                ..
            } => Some((mount_vpks, desired_enabled_addon_vpks, hints)),
            _ => None,
        })
        .expect("expected ApplyHotplug call for in-game global addon swap");
    assert_eq!(in_game_apply.0, &vec![mat_a_s.clone(), mat_b_s.clone()]);
    assert_eq!(
        in_game_apply.1,
        &vec![
            map_other_s.clone(),
            mat_a_s.clone(),
            mat_b_s.clone(),
            snd_c_s.clone()
        ]
    );
    assert!(in_game_apply.2.has_materials);
    assert!(!in_game_apply.2.has_sounds);
    let mounted_in_game = hook.snapshot().mounted_vpks;
    let pak_idx = mounted_in_game
        .iter()
        .position(|p| p == &pak01)
        .expect("pak01_dir.vpk mounted");
    let other_map_idx = mounted_in_game
        .iter()
        .position(|p| p == &map_other_s)
        .expect("OtherMap tail-mounted");
    assert!(
        other_map_idx > pak_idx,
        "non-active campaign must stay behind pak01_dir.vpk during official map reorder"
    );
    assert_eq!(mounted_in_game[0], mat_a_s);
    assert_eq!(mounted_in_game[1], mat_b_s);

    // 3. In-Game on restricted Versus server (sv_pure 1): live mount deferred with restriction warning.
    hook.set_server_policy(1, true, "versus");
    hook.clear_calls();
    let restricted_report = engine
        .set_addon_load_order(&[id_b.clone(), id_a.clone(), id_c.clone(), id_map.clone()])
        .unwrap();
    assert!(restricted_report.addonlist_synced);
    assert!(!restricted_report.applied_live);
    assert!(restricted_report
        .warnings
        .iter()
        .any(|w| w.contains("serverRestricted")));
    assert_eq!(hook.snapshot().mounted_vpks[0], mat_a_s);

    // 4. Back at Main Menu: sync_game_hotplug(false) detects priority inversion and fixes mounted order.
    hook.set_in_game_map(false, false, "");
    hook.clear_calls();
    let sync_report = engine.sync_game_hotplug(false).await.unwrap();
    assert!(sync_report.applied);
    assert_eq!(hook.snapshot().mounted_vpks[0], mat_b_s);
    assert_eq!(hook.snapshot().mounted_vpks[1], mat_a_s);
}

#[tokio::test]
async fn fail_closed_addonlist_empty_head_restricted_delete_cleanup_and_missing_import() {
    let dir = tempdir().unwrap();
    let (exe_path, mod_dir, cfg) = setup_fake_game_layout(dir.path(), true);
    let loading = Path::new(&cfg.loading_dir);
    let addonlist_path = mod_dir.join("addonlist.txt");

    let a_path = loading.join("[5001] Alpha.vpk");
    let b_path = loading.join("[5002] Beta.vpk");
    write_custom_vpk(&a_path, "Alpha", None, true, false, false);
    write_custom_vpk(&b_path, "Beta", None, true, false, false);
    let pak01 = mod_dir.join("pak01_dir.vpk").to_string_lossy().into_owned();
    let a_str = a_path.to_string_lossy().into_owned();
    let b_str = b_path.to_string_lossy().into_owned();

    let hook = Arc::new(MockGameHookBridge::new());
    let engine = make_engine(dir.path(), cfg.clone(), hook.clone());
    engine.scan().unwrap();

    let id_a = ws_addon_id(5001);
    let id_b = ws_addon_id(5002);
    let ghost_id = ws_addon_id(999999);

    // 1. Import when addonlist.txt does not exist returns NotFound with i18n key.
    let _ = fs::remove_file(&addonlist_path);
    let err = engine.import_load_order_from_addonlist().unwrap_err();
    assert!(
        matches!(err, l4a_core::CoreError::NotFound(ref msg) if msg == "priority.errors.addonlistNotFound"),
        "expected NotFound(priority.errors.addonlistNotFound), got {err:?}"
    );

    // 2. Unknown addon IDs are filtered out; empty order does not claim requires_restart while unhooked.
    hook.set_process(DiscoveredGameProcess::SecuredInstance {
        pid: 5150,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
    });
    let empty_report = engine
        .set_addon_load_order(std::slice::from_ref(&ghost_id))
        .unwrap();
    assert_eq!(empty_report.ordered_count, 0);
    assert!(!empty_report.requires_restart);
    assert!(!engine.snapshot().unwrap().load_priority.custom_order_active);

    // 3. Corrupted non-UTF8 addonlist.txt with attached hook fails closed (no ApplyHotplug RPC!).
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 5151,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });
    hook.mount_and_lock_vpks(&[pak01.clone(), b_str.clone(), a_str.clone()]);
    engine.attach_game_hook().await.unwrap();
    fs::write(&addonlist_path, [0xFF, 0xFE, 0x00, 0x81, 0xFE, 0x80]).unwrap();
    hook.clear_calls();

    let fail_report = engine
        .set_addon_load_order(&[id_b.clone(), id_a.clone()])
        .unwrap();
    assert!(!fail_report.addonlist_synced);
    assert!(!fail_report.applied_live);
    assert!(fail_report
        .warnings
        .iter()
        .any(|w| w == "game.errors.addonlistSyncFailed"));
    assert!(
        !hook
            .calls()
            .iter()
            .any(|c| matches!(c, MockHookCall::ApplyHotplug { .. })),
        "must fail closed and skip ApplyHotplug when addonlist.txt fails to decode/write"
    );

    // 4. Restricted Versus server with realistic empty HEAD (ShouldLoadAddons(1, ...) unmounted
    // third-party addons) still notifies hook so desired_enabled_addon_vpks & dirty_in_game update.
    fs::write(
        &addonlist_path,
        "\"AddonList\"\n{\n\t\"[5001] Alpha.vpk\"\t\"1\"\n\t\"[5002] Beta.vpk\"\t\"1\"\n}\n",
    )
    .unwrap();
    hook.unmount_vpks(
        5151,
        &[a_str.clone(), b_str.clone()],
        &HotplugMapState {
            phase: GameSessionPhase::MainMenu,
            level_name_short: String::new(),
            game_mode: None,
        },
    )
    .unwrap();
    hook.set_in_game_map(true, true, "c1m1_hotel");
    hook.set_server_policy(1, true, "versus");
    hook.clear_calls();

    let restricted = engine
        .set_addon_load_order(&[id_b.clone(), id_a.clone()])
        .unwrap();
    assert!(restricted.addonlist_synced);
    assert!(!restricted.applied_live);
    assert!(restricted
        .warnings
        .iter()
        .any(|w| w.contains("serverRestricted")));
    assert!(hook.snapshot().dirty_in_game);
    let restricted_apply = hook
        .calls()
        .into_iter()
        .find_map(|c| match c {
            MockHookCall::ApplyHotplug {
                mount_vpks,
                desired_enabled_addon_vpks,
                ..
            } => Some((mount_vpks, desired_enabled_addon_vpks)),
            _ => None,
        })
        .expect("must still send metadata-only ApplyHotplug when restricted with empty HEAD");
    assert!(restricted_apply.0.is_empty());
    assert_eq!(restricted_apply.1, vec![b_str.clone(), a_str.clone()]);

    // 5. Deleting an addon purges it from addon_load_order cleanly.
    hook.set_process(DiscoveredGameProcess::NotRunning);
    let delete_report = engine
        .delete_addons(std::slice::from_ref(&id_b), true, true)
        .unwrap();
    assert_eq!(delete_report.items.len(), 1);
    let after_delete = engine.snapshot().unwrap();
    assert_eq!(after_delete.load_priority.ordered_addon_ids, vec![id_a]);
}
