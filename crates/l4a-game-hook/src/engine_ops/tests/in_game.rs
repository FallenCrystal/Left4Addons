use l4a_protocol::{
    GameSessionPhase, HookRpcResponse, HotplugApplyOptions, HotplugMapState, HotplugReloadHints,
    HotplugVpkScope,
};

use super::{addon_path, assert_vpks_eq, global_vpk_scopes, pak01_path, scopes, MockEngineBackend};
use crate::engine_ops::{
    vpk_paths_equivalent, HookStateMachine, IN_GAME_MISSION_RELOAD_CMD,
    IN_GAME_POST_RELOAD_BASE_CMD, IN_GAME_SCRIPTS_HUD_RELOAD_CMD, IN_GAME_SOUNDS_RELOAD_CMD,
    MAIN_MENU_DEFERRED_HUD_SYNC_CMD, MODEL_AND_MAT_RELOAD_PSEUDO_CMD, WARNING_MAPS_DEFERRED,
};

#[test]
fn in_game_hotplug_preserves_head_priority_order_reloads_models_live_and_survives_transition() {
    let mut backend = MockEngineBackend::new_in_game("c1m1_hotel");
    let (old_vpk, high_prio_vpk, low_prio_vpk, pak01) = (
        addon_path("old_mod.vpk"),
        addon_path("high_prio_gl.vpk"),
        addon_path("new_skin.vpk"),
        pak01_path(),
    );
    backend.add_disk_file(&high_prio_vpk);

    let mut machine = HookStateMachine::new(backend, true);
    let (report, snapshot) = machine.apply_ok(
        &[&old_vpk],
        &[&high_prio_vpk, &low_prio_vpk],
        &[&high_prio_vpk, &low_prio_vpk],
        HotplugReloadHints {
            has_materials: true,
            has_sounds: true,
            has_scripts_or_hud: true,
            has_missions_or_modes: true,
            has_models: true,
            has_maps: true,
            ..Default::default()
        },
        global_vpk_scopes(&[&old_vpk, &high_prio_vpk, &low_prio_vpk]),
    );
    assert!(report.applied);
    assert_eq!(report.phase, GameSessionPhase::InGame);
    assert!(report.deferred_to_main_menu);
    assert!(snapshot.dirty_in_game);
    assert_eq!(
        report.executed_commands,
        vec![
            MODEL_AND_MAT_RELOAD_PSEUDO_CMD,
            IN_GAME_SCRIPTS_HUD_RELOAD_CMD,
            IN_GAME_MISSION_RELOAD_CMD,
            IN_GAME_SOUNDS_RELOAD_CMD,
        ]
    );
    // Models hot-swap live via Studio_ReloadModels(true), so only maps emit a deferred warning!
    assert_eq!(report.warnings, vec![WARNING_MAPS_DEFERRED]);
    // Verify exact HEAD priority order: [high_prio_vpk, low_prio_vpk, pak01_dir.vpk]!
    assert_vpks_eq(
        &snapshot.mounted_vpks,
        &[&high_prio_vpk, &low_prio_vpk, &pak01],
    );
    assert!(!snapshot
        .mounted_vpks
        .iter()
        .any(|m| vpk_paths_equivalent(m, &old_vpk)));
    assert_eq!(machine.backend().models_and_materials_reloaded_count, 1);

    // Also test model-only swap without scripts_or_hud: must emit IN_GAME_POST_RELOAD_BASE_CMD!
    let (report_model_only, _) = machine.apply_ok(
        &[],
        &[&high_prio_vpk],
        &[&high_prio_vpk, &low_prio_vpk],
        HotplugReloadHints {
            has_models: true,
            ..Default::default()
        },
        HotplugApplyOptions::default(),
    );
    assert_eq!(
        report_model_only.executed_commands,
        vec![
            MODEL_AND_MAT_RELOAD_PSEUDO_CMD,
            IN_GAME_POST_RELOAD_BASE_CMD
        ]
    );
    assert!(report_model_only.warnings.is_empty());

    // Simulate chapter transition c1m1_hotel -> c1m2_streets where engine's ShouldLoadAddons
    // re-mounts old_vpk at head and drops hotplugged addons from stale g_AddonInfo.
    machine
        .backend_mut()
        .set_map_vpks("c1m2_streets", &[&old_vpk, &pak01]);
    machine.tick_reconcile();
    assert!(machine.is_dirty_in_game());
    machine.assert_mounted(&[&high_prio_vpk, &low_prio_vpk, &pak01]);
    assert_eq!(machine.backend().models_and_materials_reloaded_count, 3);
    assert_eq!(machine.backend().textures_reloaded_unlocked_count, 3);

    // Now simulate player disconnecting back to Main Menu: auto-sync must fire without render lock
    // and include deferred `hud_reloadscheme` because `has_scripts_or_hud` was hotplugged in-game!
    {
        let b = machine.backend_mut();
        b.remove_disk_file(&old_vpk);
        b.disconnect_to_menu();
    }
    machine.tick_reconcile();
    assert!(!machine.is_dirty_in_game());
    assert!(machine.session_unmounted_vpks().is_empty());
    assert_eq!(
        machine.backend().executed_cmds,
        vec![MAIN_MENU_DEFERRED_HUD_SYNC_CMD]
    );
    assert_eq!(machine.backend().mutation_depth, 0);
    assert_eq!(machine.backend().render_lock_depth, 0);
}

#[test]
fn in_game_hotplug_and_chapter_transition_never_force_mount_unmounted_campaign_vpks() {
    let mut backend = MockEngineBackend::new_in_game("c2m1_highway");
    let (existing_skin, yichang_campaign, new_rifle, pak01) = (
        addon_path("old_mod.vpk"),
        addon_path("[2802325803]宜昌市V5.01.vpk"),
        addon_path("new_rifle.vpk"),
        pak01_path(),
    );

    // Both `yichang_campaign` and `new_rifle` exist on disk, while `ShouldLoadAddons` intentionally
    // left `yichang_campaign` unmounted when entering `c2m1_highway`.
    backend.add_disk_files(&[&yichang_campaign, &new_rifle]);
    backend.mounted_vpks = vec![existing_skin.clone(), pak01.clone()];

    let mut machine = HookStateMachine::new(backend, true);
    let (_, snapshot) = machine.apply_ok(
        &[],
        &[&new_rifle],
        &[&yichang_campaign, &new_rifle, &existing_skin],
        HotplugReloadHints {
            has_models: true,
            ..Default::default()
        },
        global_vpk_scopes(&[&new_rifle]),
    );
    assert!(
        !snapshot
            .mounted_vpks
            .iter()
            .any(|m| vpk_paths_equivalent(m, &yichang_campaign)),
        "unrelated campaign VPK (宜昌市) MUST NOT be force-mounted during in-game hotplug!"
    );
    assert_vpks_eq(
        &snapshot.mounted_vpks,
        &[&new_rifle, &existing_skin, &pak01],
    );

    // Chapter transition c2m1_highway -> c2m2_fairgrounds: `yichang_campaign` must STILL stay unmounted!
    machine
        .backend_mut()
        .set_map_vpks("c2m2_fairgrounds", &[&existing_skin, &pak01]);
    machine.tick_reconcile();
    assert!(
        !machine.backend().is_mounted(&yichang_campaign),
        "chapter transition must NOT force-mount unmounted campaign VPKs from desired_enabled_addon_vpks!"
    );
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &new_rifle
    ));

    // Switching directly to Yichang City (`yichang01`), where `ShouldLoadAddons` natively mounts
    // `yichang_campaign`: `tick_reconcile` must preserve `yichang_campaign` alongside `new_rifle`!
    machine
        .backend_mut()
        .set_map_vpks("yichang01", &[&yichang_campaign, &existing_skin, &pak01]);
    machine.tick_reconcile();
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &yichang_campaign
    ));
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[1],
        &new_rifle
    ));
}

#[test]
fn singleplayer_tail_mounted_campaigns_never_hoist_ahead_of_pak01_or_trigger_spurious_reloads() {
    let mut backend = MockEngineBackend::new_in_game("c1m1_hotel");
    let update_pak = r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\update\pak01_dir.vpk";
    let (base_pak, skin_vpk, dormant_campaign_a, dormant_campaign_b) = (
        pak01_path(),
        addon_path("ak_skin.vpk"),
        addon_path("yichang_campaign.vpk"),
        addon_path("bts_campaign.vpk"),
    );

    backend.add_disk_files(&[&skin_vpk, &dormant_campaign_a, &dormant_campaign_b]);
    backend.set_map_vpks(
        "c1m1_hotel",
        &[
            update_pak,
            &base_pak,
            &dormant_campaign_a,
            &dormant_campaign_b,
        ],
    );

    let mut machine = HookStateMachine::new(backend, true);

    // 1. Hot-mount global `skin_vpk` while `dormant_campaign_a` & `b` are in `desired_enabled_addon_vpks`
    //    AND tail-mounted behind `pak01_dir.vpk`: only `skin_vpk` may move to HEAD!
    let (report, snapshot) = machine.apply_ok(
        &[],
        &[&skin_vpk],
        &[&dormant_campaign_a, &skin_vpk, &dormant_campaign_b],
        HotplugReloadHints {
            has_materials: true,
            ..Default::default()
        },
        global_vpk_scopes(&[&skin_vpk]),
    );
    assert_eq!(report.mounted_vpks, vec![skin_vpk.clone()]);
    assert_vpks_eq(
        &snapshot.mounted_vpks,
        &[
            &skin_vpk,
            update_pak,
            &base_pak,
            &dormant_campaign_a,
            &dormant_campaign_b,
        ],
    );

    // 2. Now reset to a clean session and only unmount a tail-mounted dormant campaign (`dormant_campaign_b`),
    //    then transition chapters `c1m1_hotel -> c1m2_streets` where `ShouldLoadAddons` re-appends `dormant_campaign_b`
    //    at TAIL: `tick_reconcile` must re-unmount `dormant_campaign_b` WITHOUT running `r_flushlod`!
    let mut backend2 = MockEngineBackend::new_in_game("c1m1_hotel");
    backend2.add_disk_file(&dormant_campaign_b);
    backend2.set_map_vpks("c1m1_hotel", &[&base_pak, &dormant_campaign_b]);

    let mut machine2 = HookStateMachine::new(backend2, true);
    machine2.tick_reconcile();
    let _ = machine2.apply(
        &[&dormant_campaign_b],
        &[],
        &[],
        HotplugReloadHints::default(),
        scopes(&[(
            &dormant_campaign_b,
            HotplugVpkScope::Selective {
                maps: vec!["campaign_b_chapter".into()],
            },
        )]),
    );
    assert_eq!(machine2.backend().models_and_materials_reloaded_count, 0);

    // Simulate ShouldLoadAddons re-appending dormant_campaign_b at tail behind pak01_dir.vpk
    machine2
        .backend_mut()
        .set_map_vpks("c1m2_streets", &[&base_pak, &dormant_campaign_b]);
    machine2.tick_reconcile();
    assert_eq!(machine2.backend().mounted_vpks, vec![base_pak]);
    assert_eq!(
        machine2.backend().models_and_materials_reloaded_count,
        0,
        "unmounting a tail-only dormant campaign during chapter transition must not trigger r_flushlod"
    );
}

#[test]
fn in_game_priority_only_reorder_survives_chapter_transition() {
    let mut backend = MockEngineBackend::new_in_game("c1m1_hotel");
    let (first_vpk, second_vpk, pak01) = (
        addon_path("first_skin.vpk"),
        addon_path("second_skin.vpk"),
        pak01_path(),
    );
    backend.add_disk_files(&[&first_vpk, &second_vpk]);
    backend.set_map_vpks("c1m1_hotel", &[&first_vpk, &second_vpk, &pak01]);

    let mut machine = HookStateMachine::new(backend, true);

    // Pure priority reorder in-game (`mount_vpks` and `unmount_vpks` are both empty)
    let (report, snapshot) = machine.apply_ok(
        &[],
        &[],
        &[&second_vpk, &first_vpk],
        HotplugReloadHints {
            force_full_reload: true,
            ..Default::default()
        },
        HotplugApplyOptions::default(),
    );
    assert!(report.applied);
    assert!(snapshot.dirty_in_game);
    assert_vpks_eq(&snapshot.mounted_vpks, &[&second_vpk, &first_vpk, &pak01]);

    // Chapter transition c1m1_hotel -> c1m2_streets where ShouldLoadAddons resets order
    // back to stale g_AddonInfo [first_vpk, second_vpk, pak01]: tick_reconcile must restore [second_vpk, first_vpk]!
    machine
        .backend_mut()
        .set_map_vpks("c1m2_streets", &[&first_vpk, &second_vpk, &pak01]);
    machine.tick_reconcile();
    machine.assert_mounted(&[&second_vpk, &first_vpk, &pak01]);
}

#[test]
fn unmount_checks_the_expected_map_on_the_game_thread() {
    let backend = MockEngineBackend::new_in_game("next_chapter");
    let mounted = backend.mounted_vpks.clone();
    let mut machine = HookStateMachine::new(backend, true);

    let response = machine.unmount(
        &[&mounted[0]],
        false,
        Some(HotplugMapState {
            phase: GameSessionPhase::InGame,
            level_name_short: "previous_chapter".into(),
            game_mode: None,
        }),
    );

    assert!(matches!(response, HookRpcResponse::MapChanged));
    assert_eq!(machine.backend().mounted_vpks, mounted);
    assert_eq!(machine.backend().mutation_begins, 0);
}

#[test]
fn apply_hotplug_checks_the_map_before_unmounting() {
    let backend = MockEngineBackend::new_in_game("next_chapter");
    let mounted = backend.mounted_vpks.clone();
    let mut machine = HookStateMachine::new(backend, true);

    for (phase, level) in [
        (GameSessionPhase::InGame, "previous_chapter"),
        (GameSessionPhase::LoadingMap, ""),
    ] {
        if phase == GameSessionPhase::LoadingMap {
            machine.backend_mut().is_in_game = false;
            machine.backend_mut().level_name_short.clear();
        }
        let response = machine.apply(
            &[&mounted[0]],
            &[],
            &[],
            HotplugReloadHints::full(),
            HotplugApplyOptions {
                expected_map: Some(HotplugMapState {
                    phase,
                    level_name_short: level.into(),
                    game_mode: None,
                }),
                ..Default::default()
            },
        );
        assert!(matches!(response, HookRpcResponse::MapChanged));
    }
    assert_eq!(machine.backend().mounted_vpks, mounted);
    assert_eq!(machine.backend().mutation_begins, 0);
}

#[test]
fn temporary_restore_rejects_a_mode_change_on_the_same_chapter() {
    let mut backend = MockEngineBackend::new_in_game("c1m1_hotel");
    let mode = addon_path("mode.vpk");
    backend.add_disk_file(&mode);
    backend.game_mode = "mutation15".into();
    let mut machine = HookStateMachine::new(backend, true);
    let response = machine.apply(
        &[],
        &[&mode],
        &[&mode],
        HotplugReloadHints::default(),
        HotplugApplyOptions {
            expected_map: Some(HotplugMapState {
                phase: GameSessionPhase::InGame,
                level_name_short: "c1m1_hotel".into(),
                game_mode: Some("mutation12".into()),
            }),
            temporary_restore: true,
            ..Default::default()
        },
    );
    assert!(matches!(response, HookRpcResponse::MapChanged));
    assert!(!machine.backend().is_mounted(&mode));
    assert_eq!(machine.backend().mutation_begins, 0);
}
