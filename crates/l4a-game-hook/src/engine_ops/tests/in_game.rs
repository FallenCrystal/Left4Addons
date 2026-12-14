use l4a_protocol::{
    GameSessionPhase, HookRpcRequest, HookRpcResponse, HotplugApplyOptions, HotplugMapState,
    HotplugReloadHints, HotplugVpkScope, HotplugVpkScopeEntry,
};

use super::{global_vpk_scopes, MockEngineBackend};
use crate::engine_ops::{
    vpk_paths_equivalent, HookStateMachine, IN_GAME_MISSION_RELOAD_CMD,
    IN_GAME_POST_RELOAD_BASE_CMD, IN_GAME_SCRIPTS_HUD_RELOAD_CMD, IN_GAME_SOUNDS_RELOAD_CMD,
    MAIN_MENU_DEFERRED_HUD_SYNC_CMD, MODEL_AND_MAT_RELOAD_PSEUDO_CMD, WARNING_MAPS_DEFERRED,
};

#[test]
fn in_game_hotplug_preserves_head_priority_order_reloads_models_live_and_survives_transition() {
    let mut backend = MockEngineBackend::new_main_menu();
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name = "maps/c1m1_hotel.bsp".to_string();
    backend.level_name_short = "c1m1_hotel".to_string();

    let old_vpk =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\old_mod.vpk".to_string();
    let high_prio_vpk =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\high_prio_gl.vpk"
            .to_string();
    let low_prio_vpk =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\new_skin.vpk"
            .to_string();
    backend.add_disk_file(&high_prio_vpk);

    let mut machine = HookStateMachine::new(backend, true);
    let resp = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![old_vpk.clone()],
        mount_vpks: vec![high_prio_vpk.clone(), low_prio_vpk.clone()],
        desired_enabled_addon_vpks: vec![high_prio_vpk.clone(), low_prio_vpk.clone()],
        hints: HotplugReloadHints {
            has_materials: true,
            has_sounds: true,
            has_soundscripts: false,
            has_scripts_or_hud: true,
            has_missions_or_modes: true,
            has_models: true,
            has_maps: true,
            force_full_reload: false,
        },
        options: global_vpk_scopes(&[&old_vpk, &high_prio_vpk, &low_prio_vpk]),
    });

    match resp {
        HookRpcResponse::HotplugApplied { report, snapshot } => {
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
            assert_eq!(snapshot.mounted_vpks.len(), 3);
            assert!(vpk_paths_equivalent(
                &snapshot.mounted_vpks[0],
                &high_prio_vpk
            ));
            assert!(vpk_paths_equivalent(
                &snapshot.mounted_vpks[1],
                &low_prio_vpk
            ));
            assert!(snapshot.mounted_vpks[2].ends_with("pak01_dir.vpk"));
            assert!(!snapshot
                .mounted_vpks
                .iter()
                .any(|m| vpk_paths_equivalent(m, &old_vpk)));
            assert_eq!(machine.backend().models_and_materials_reloaded_count, 1);
        }
        other => panic!("unexpected response: {other:?}"),
    }

    // Also test model-only swap without scripts_or_hud: must emit IN_GAME_POST_RELOAD_BASE_CMD!
    let resp_model_only = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![],
        mount_vpks: vec![high_prio_vpk.clone()],
        desired_enabled_addon_vpks: vec![high_prio_vpk.clone(), low_prio_vpk.clone()],
        hints: HotplugReloadHints {
            has_models: true,
            ..Default::default()
        },
        options: HotplugApplyOptions::default(),
    });
    if let HookRpcResponse::HotplugApplied { report, .. } = resp_model_only {
        assert_eq!(
            report.executed_commands,
            vec![
                MODEL_AND_MAT_RELOAD_PSEUDO_CMD,
                IN_GAME_POST_RELOAD_BASE_CMD
            ]
        );
        assert!(report.warnings.is_empty());
    } else {
        panic!("expected HotplugApplied");
    }

    // Simulate chapter transition c1m1_hotel -> c1m2_streets where engine's ShouldLoadAddons
    // re-mounts old_vpk at head and drops hotplugged addons from stale g_AddonInfo.
    {
        let b = machine.backend_mut();
        b.level_name = "maps/c1m2_streets.bsp".to_string();
        b.level_name_short = "c1m2_streets".to_string();
        b.mounted_vpks = vec![
            old_vpk.clone(),
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\pak01_dir.vpk".to_string(),
        ];
    }

    machine.tick_reconcile();
    assert!(machine.is_dirty_in_game());
    assert_eq!(machine.backend().mounted_vpks.len(), 3);
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &high_prio_vpk
    ));
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[1],
        &low_prio_vpk
    ));
    assert!(machine.backend().mounted_vpks[2].ends_with("pak01_dir.vpk"));
    assert_eq!(machine.backend().models_and_materials_reloaded_count, 3);
    assert_eq!(machine.backend().textures_reloaded_unlocked_count, 3);

    // Now simulate player disconnecting back to Main Menu: auto-sync must fire without render lock
    // and include deferred `hud_reloadscheme` because `has_scripts_or_hud` was hotplugged in-game!
    {
        let b = machine.backend_mut();
        b.remove_disk_file(&old_vpk);
        b.is_connected = false;
        b.is_in_game = false;
        b.level_name.clear();
        b.level_name_short.clear();
        b.executed_cmds.clear();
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
    let mut backend = MockEngineBackend::new_main_menu();
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name = "maps/c2m1_highway.bsp".to_string();
    backend.level_name_short = "c2m1_highway".to_string();

    let existing_skin =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\old_mod.vpk".to_string();
    let yichang_campaign =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\[2802325803]宜昌市V5.01.vpk"
            .to_string();
    let new_rifle =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\new_rifle.vpk"
            .to_string();
    let pak01 =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\pak01_dir.vpk".to_string();

    // Both `yichang_campaign` and `new_rifle` exist on disk, while `ShouldLoadAddons` intentionally
    // left `yichang_campaign` unmounted when entering `c2m1_highway`.
    backend.add_disk_file(&yichang_campaign);
    backend.add_disk_file(&new_rifle);
    backend.mounted_vpks = vec![existing_skin.clone(), pak01.clone()];

    let mut machine = HookStateMachine::new(backend, true);
    let resp = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![],
        mount_vpks: vec![new_rifle.clone()],
        desired_enabled_addon_vpks: vec![
            yichang_campaign.clone(),
            new_rifle.clone(),
            existing_skin.clone(),
        ],
        hints: HotplugReloadHints {
            has_models: true,
            ..Default::default()
        },
        options: global_vpk_scopes(&[&new_rifle]),
    });

    match resp {
        HookRpcResponse::HotplugApplied { snapshot, .. } => {
            assert!(
                !snapshot
                    .mounted_vpks
                    .iter()
                    .any(|m| vpk_paths_equivalent(m, &yichang_campaign)),
                "unrelated campaign VPK (宜昌市) MUST NOT be force-mounted during in-game hotplug!"
            );
            assert!(vpk_paths_equivalent(&snapshot.mounted_vpks[0], &new_rifle));
            assert!(vpk_paths_equivalent(
                &snapshot.mounted_vpks[1],
                &existing_skin
            ));
            assert!(snapshot.mounted_vpks[2].ends_with("pak01_dir.vpk"));
        }
        other => panic!("unexpected response: {other:?}"),
    }

    // Chapter transition c2m1_highway -> c2m2_fairgrounds: `yichang_campaign` must STILL stay unmounted!
    {
        let b = machine.backend_mut();
        b.level_name = "maps/c2m2_fairgrounds.bsp".to_string();
        b.level_name_short = "c2m2_fairgrounds".to_string();
        b.mounted_vpks = vec![existing_skin.clone(), pak01.clone()];
    }
    machine.tick_reconcile();
    assert!(
        !machine
            .backend()
            .mounted_vpks
            .iter()
            .any(|m| vpk_paths_equivalent(m, &yichang_campaign)),
        "chapter transition must NOT force-mount unmounted campaign VPKs from desired_enabled_addon_vpks!"
    );
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &new_rifle
    ));

    // Switching directly to Yichang City (`yichang01`), where `ShouldLoadAddons` natively mounts
    // `yichang_campaign`: `tick_reconcile` must preserve `yichang_campaign` alongside `new_rifle`!
    {
        let b = machine.backend_mut();
        b.level_name = "maps/yichang01.bsp".to_string();
        b.level_name_short = "yichang01".to_string();
        b.mounted_vpks = vec![yichang_campaign.clone(), existing_skin.clone(), pak01];
    }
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
    let mut backend = MockEngineBackend::new_main_menu();
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name = "maps/c1m1_hotel.bsp".to_string();
    backend.level_name_short = "c1m1_hotel".to_string();

    let update_pak =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\update\pak01_dir.vpk".to_string();
    let base_pak =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\pak01_dir.vpk".to_string();
    let skin_vpk =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\ak_skin.vpk".to_string();
    let dormant_campaign_a =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\yichang_campaign.vpk"
            .to_string();
    let dormant_campaign_b =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\bts_campaign.vpk"
            .to_string();

    backend.add_disk_file(&skin_vpk);
    backend.add_disk_file(&dormant_campaign_a);
    backend.add_disk_file(&dormant_campaign_b);
    backend.mounted_vpks = vec![
        update_pak.clone(),
        base_pak.clone(),
        dormant_campaign_a.clone(),
        dormant_campaign_b.clone(),
    ];

    let mut machine = HookStateMachine::new(backend, true);

    // 1. Hot-mount global `skin_vpk` while `dormant_campaign_a` & `b` are in `desired_enabled_addon_vpks`
    //    AND tail-mounted behind `pak01_dir.vpk`: only `skin_vpk` may move to HEAD!
    let resp = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![],
        mount_vpks: vec![skin_vpk.clone()],
        desired_enabled_addon_vpks: vec![
            dormant_campaign_a.clone(),
            skin_vpk.clone(),
            dormant_campaign_b.clone(),
        ],
        hints: HotplugReloadHints {
            has_materials: true,
            ..Default::default()
        },
        options: global_vpk_scopes(&[&skin_vpk]),
    });
    if let HookRpcResponse::HotplugApplied { report, snapshot } = resp {
        assert_eq!(report.mounted_vpks, vec![skin_vpk.clone()]);
        assert!(vpk_paths_equivalent(&snapshot.mounted_vpks[0], &skin_vpk));
        assert_eq!(snapshot.mounted_vpks[1], update_pak);
        assert_eq!(snapshot.mounted_vpks[2], base_pak);
        assert!(vpk_paths_equivalent(
            &snapshot.mounted_vpks[3],
            &dormant_campaign_a
        ));
        assert!(vpk_paths_equivalent(
            &snapshot.mounted_vpks[4],
            &dormant_campaign_b
        ));
    } else {
        panic!("expected HotplugApplied");
    }

    // 2. Now reset to a clean session and only unmount a tail-mounted dormant campaign (`dormant_campaign_b`),
    //    then transition chapters `c1m1_hotel -> c1m2_streets` where `ShouldLoadAddons` re-appends `dormant_campaign_b`
    //    at TAIL: `tick_reconcile` must re-unmount `dormant_campaign_b` WITHOUT running `r_flushlod`!
    let mut backend2 = MockEngineBackend::new_main_menu();
    backend2.is_connected = true;
    backend2.is_in_game = true;
    backend2.level_name = "maps/c1m1_hotel.bsp".to_string();
    backend2.level_name_short = "c1m1_hotel".to_string();
    backend2.add_disk_file(&dormant_campaign_b);
    backend2.mounted_vpks = vec![base_pak.clone(), dormant_campaign_b.clone()];

    let mut machine2 = HookStateMachine::new(backend2, true);
    machine2.tick_reconcile();
    let _ = machine2.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![dormant_campaign_b.clone()],
        mount_vpks: vec![],
        desired_enabled_addon_vpks: vec![],
        hints: HotplugReloadHints::default(),
        options: HotplugApplyOptions {
            vpk_scopes: vec![HotplugVpkScopeEntry {
                path: dormant_campaign_b.clone(),
                scope: HotplugVpkScope::Selective {
                    maps: vec!["campaign_b_chapter".into()],
                },
            }],
            ..Default::default()
        },
    });
    assert_eq!(machine2.backend().models_and_materials_reloaded_count, 0);

    {
        let b = machine2.backend_mut();
        b.level_name = "maps/c1m2_streets.bsp".to_string();
        b.level_name_short = "c1m2_streets".to_string();
        // Simulate ShouldLoadAddons re-appending dormant_campaign_b at tail behind pak01_dir.vpk
        b.mounted_vpks = vec![base_pak.clone(), dormant_campaign_b.clone()];
    }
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
    let mut backend = MockEngineBackend::new_main_menu();
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name = "maps/c1m1_hotel.bsp".to_string();
    backend.level_name_short = "c1m1_hotel".to_string();

    let first_vpk =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\first_skin.vpk"
            .to_string();
    let second_vpk =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\second_skin.vpk"
            .to_string();
    let pak01 =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\pak01_dir.vpk".to_string();

    backend.add_disk_file(&first_vpk);
    backend.add_disk_file(&second_vpk);
    backend.mounted_vpks = vec![first_vpk.clone(), second_vpk.clone(), pak01.clone()];

    let mut machine = HookStateMachine::new(backend, true);

    // Pure priority reorder in-game (`mount_vpks` and `unmount_vpks` are both empty)
    let resp = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![],
        mount_vpks: vec![],
        desired_enabled_addon_vpks: vec![second_vpk.clone(), first_vpk.clone()],
        hints: HotplugReloadHints {
            force_full_reload: true,
            ..Default::default()
        },
        options: HotplugApplyOptions::default(),
    });

    match resp {
        HookRpcResponse::HotplugApplied { report, snapshot } => {
            assert!(report.applied);
            assert!(snapshot.dirty_in_game);
            assert_eq!(snapshot.mounted_vpks.len(), 3);
            assert!(vpk_paths_equivalent(&snapshot.mounted_vpks[0], &second_vpk));
            assert!(vpk_paths_equivalent(&snapshot.mounted_vpks[1], &first_vpk));
            assert_eq!(snapshot.mounted_vpks[2], pak01);
        }
        other => panic!("unexpected response: {other:?}"),
    }

    // Chapter transition c1m1_hotel -> c1m2_streets where ShouldLoadAddons resets order
    // back to stale g_AddonInfo [first_vpk, second_vpk, pak01]: tick_reconcile must restore [second_vpk, first_vpk]!
    {
        let b = machine.backend_mut();
        b.level_name = "maps/c1m2_streets.bsp".to_string();
        b.level_name_short = "c1m2_streets".to_string();
        b.mounted_vpks = vec![first_vpk.clone(), second_vpk.clone(), pak01.clone()];
    }

    machine.tick_reconcile();
    assert_eq!(machine.backend().mounted_vpks.len(), 3);
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &second_vpk
    ));
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[1],
        &first_vpk
    ));
    assert_eq!(machine.backend().mounted_vpks[2], pak01);
}

#[test]
fn unmount_checks_the_expected_map_on_the_game_thread() {
    let mut backend = MockEngineBackend::new_main_menu();
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name_short = "next_chapter".into();
    let mounted = backend.mounted_vpks.clone();
    let mut machine = HookStateMachine::new(backend, true);

    let response = machine.handle_request(HookRpcRequest::UnmountVpks {
        paths: vec![mounted[0].clone()],
        record_session_unmount: false,
        expected_map: Some(HotplugMapState {
            phase: GameSessionPhase::InGame,
            level_name_short: "previous_chapter".into(),
            game_mode: None,
        }),
    });

    assert!(matches!(response, HookRpcResponse::MapChanged));
    assert_eq!(machine.backend().mounted_vpks, mounted);
    assert_eq!(machine.backend().mutation_begins, 0);
}

#[test]
fn apply_hotplug_checks_the_map_before_unmounting() {
    let mut backend = MockEngineBackend::new_main_menu();
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name_short = "next_chapter".into();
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
        let response = machine.handle_request(HookRpcRequest::ApplyHotplug {
            unmount_vpks: vec![mounted[0].clone()],
            mount_vpks: Vec::new(),
            desired_enabled_addon_vpks: Vec::new(),
            hints: HotplugReloadHints::full(),
            options: HotplugApplyOptions {
                expected_map: Some(HotplugMapState {
                    phase,
                    level_name_short: level.into(),
                    game_mode: None,
                }),
                ..Default::default()
            },
        });
        assert!(matches!(response, HookRpcResponse::MapChanged));
    }
    assert_eq!(machine.backend().mounted_vpks, mounted);
    assert_eq!(machine.backend().mutation_begins, 0);
}

#[test]
fn temporary_restore_rejects_a_mode_change_on_the_same_chapter() {
    let mut backend = MockEngineBackend::new_main_menu();
    let mode = format!(r"{}\addons\mode.vpk", backend.mod_dir);
    backend.add_disk_file(&mode);
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name_short = "c1m1_hotel".into();
    backend.game_mode = "mutation15".into();
    let mut machine = HookStateMachine::new(backend, true);
    let response = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: vec![mode.clone()],
        desired_enabled_addon_vpks: vec![mode.clone()],
        hints: HotplugReloadHints::default(),
        options: HotplugApplyOptions {
            expected_map: Some(HotplugMapState {
                phase: GameSessionPhase::InGame,
                level_name_short: "c1m1_hotel".into(),
                game_mode: Some("mutation12".into()),
            }),
            temporary_restore: true,
            ..Default::default()
        },
    });
    assert!(matches!(response, HookRpcResponse::MapChanged));
    assert!(machine
        .backend()
        .mounted_vpks
        .iter()
        .all(|path| !vpk_paths_equivalent(path, &mode)));
    assert_eq!(machine.backend().mutation_begins, 0);
}
