use l4a_protocol::{
    GameSessionPhase, HookRpcRequest, HookRpcResponse, HotplugApplyOptions, HotplugReloadHints,
};

use super::MockEngineBackend;
use crate::engine_ops::{
    vpk_paths_equivalent, HookStateMachine, MAIN_MENU_EXTRA_RELOAD_CMD, MAIN_MENU_SYNC_CMD,
    MODEL_AND_MAT_RELOAD_PSEUDO_CMD,
};

#[test]
fn unmount_vpks_matches_case_insensitively_and_tracks_session_unmounts() {
    let backend = MockEngineBackend::new_main_menu();
    let mut machine = HookStateMachine::new(backend, true);

    let resp = machine.handle_request(HookRpcRequest::UnmountVpks {
        paths: vec![
            r"\\?\g:/steamlibrary/steamapps/common/left 4 dead 2/left4dead2/addons/OLD_MOD.VPK"
                .into(),
        ],
        record_session_unmount: true,
        expected_map: None,
    });

    match resp {
        HookRpcResponse::Unmounted {
            unmounted_vpks,
            snapshot,
        } => {
            assert_eq!(unmounted_vpks.len(), 1);
            assert_eq!(snapshot.mounted_vpks.len(), 1);
            assert!(snapshot.mounted_vpks[0].ends_with("pak01_dir.vpk"));
            assert_eq!(machine.session_unmounted_vpks().len(), 1);
            assert_eq!(machine.backend().mutation_depth, 0);
            assert_eq!(
                machine.backend().mutation_begins,
                machine.backend().mutation_ends
            );
        }
        other => panic!("unexpected response: {other:?}"),
    }

    // Temporary pre-unmount (`record_session_unmount = false`) must release file locks without
    // poisoning `session_unmounted_vpks` if the subsequent disk mutation is cancelled/rolled back!
    let mut backend2 = MockEngineBackend::new_main_menu();
    backend2.is_connected = true;
    backend2.is_in_game = true;
    backend2.level_name_short = "c1m1_hotel".to_string();
    let mut machine2 = HookStateMachine::new(backend2, true);
    let resp2 = machine2.handle_request(HookRpcRequest::UnmountVpks {
        paths: vec![
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\old_mod.vpk".into(),
        ],
        record_session_unmount: false,
        expected_map: None,
    });
    assert!(matches!(resp2, HookRpcResponse::Unmounted { .. }));
    assert!(
        machine2.session_unmounted_vpks().is_empty(),
        "temporary pre-unmount must not poison session_unmounted_vpks"
    );
}

#[test]
fn main_menu_post_sync_tick_evicts_remounted_dummy_vpks_after_deferred_cbuf_execute() {
    let mut backend = MockEngineBackend::new_main_menu();
    let real_skin =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\new_skin.vpk"
            .to_string();
    let dummy_ws =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\workshop\12345.vpk"
            .to_string();
    let pak01 =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\pak01_dir.vpk".to_string();
    backend.remove_disk_file(
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\old_mod.vpk",
    );
    backend.add_disk_file(&dummy_ws);
    let mut machine = HookStateMachine::new(backend, true);

    let _ = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![],
        mount_vpks: vec![real_skin.clone()],
        desired_enabled_addon_vpks: vec![real_skin.clone()],
        hints: HotplugReloadHints::default(),
        options: HotplugApplyOptions::default(),
    });
    assert!(machine.needs_periodic_reconcile());

    // Simulate real L4D2 `CEngine::Frame -> Cbuf_Execute("update_addon_paths")` running *after*
    // `PollInputState` returns, which re-scans `addons\workshop\*.vpk` and mounts `dummy_ws`!
    machine.backend_mut().mounted_vpks = vec![dummy_ws.clone(), real_skin.clone(), pak01.clone()];

    machine.tick_reconcile();
    assert!(!machine.needs_periodic_reconcile());
    assert_eq!(machine.backend().mounted_vpks.len(), 2);
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &real_skin
    ));
    assert!(
        !machine
            .backend()
            .mounted_vpks
            .iter()
            .any(|m| vpk_paths_equivalent(m, &dummy_ws)),
        "post-frame reconcile must evict Dummy VPKs remounted by asynchronous update_addon_paths"
    );
}

#[test]
fn main_menu_hotplug_runs_update_addon_paths_and_mounts_ahead_of_pak01() {
    let mut backend = MockEngineBackend::new_main_menu();
    backend.remove_disk_file(
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\old_mod.vpk",
    );

    let mut machine = HookStateMachine::new(backend, true);
    let new_vpk = r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\new_skin.vpk"
        .to_string();
    let old_vpk =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\old_mod.vpk".to_string();

    let resp = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![old_vpk],
        mount_vpks: vec![new_vpk.clone()],
        desired_enabled_addon_vpks: vec![new_vpk.clone()],
        hints: HotplugReloadHints {
            has_materials: true,
            has_scripts_or_hud: true,
            ..Default::default()
        },
        options: HotplugApplyOptions::default(),
    });

    match resp {
        HookRpcResponse::HotplugApplied { report, snapshot } => {
            assert!(report.applied);
            assert_eq!(report.phase, GameSessionPhase::MainMenu);
            assert!(!report.deferred_to_main_menu);
            assert!(!snapshot.dirty_in_game);
            assert_eq!(report.unmounted_vpks.len(), 1);
            assert_eq!(report.mounted_vpks, vec![new_vpk.clone()]);
            // Verify custom addon VPK is at index 0 AHEAD of pak01_dir.vpk!
            assert!(vpk_paths_equivalent(&snapshot.mounted_vpks[0], &new_vpk));
            assert!(snapshot.mounted_vpks[1].ends_with("pak01_dir.vpk"));
            assert!(report
                .executed_commands
                .contains(&MAIN_MENU_SYNC_CMD.into()));
            assert!(report
                .executed_commands
                .contains(&MAIN_MENU_EXTRA_RELOAD_CMD.into()));
            assert!(report
                .executed_commands
                .contains(&MODEL_AND_MAT_RELOAD_PSEUDO_CMD.into()));
            assert_eq!(machine.backend().models_and_materials_reloaded_count, 1);
            assert_eq!(machine.backend().mutation_depth, 0);
            assert_eq!(machine.backend().render_lock_depth, 0);
        }
        other => panic!("unexpected response: {other:?}"),
    }
}

#[test]
fn main_menu_disabling_all_addons_still_evicts_dummy_vpks_on_reconcile() {
    let mut backend = MockEngineBackend::new_main_menu();
    let dummy_ws =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\workshop\99999.vpk"
            .to_string();
    let pak01 =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\pak01_dir.vpk".to_string();
    backend.mounted_vpks = vec![pak01.clone()];
    let mut machine = HookStateMachine::new(backend, true);

    let _ = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![],
        mount_vpks: vec![],
        desired_enabled_addon_vpks: vec![],
        hints: HotplugReloadHints::default(),
        options: HotplugApplyOptions::default(),
    });
    machine.backend_mut().mounted_vpks = vec![dummy_ws.clone(), pak01.clone()];
    machine.tick_reconcile();
    // Post-sync reconcile evicts dummy VPKs even when zero real addons remain enabled.
    let snapshot = machine.current_snapshot();
    assert_eq!(snapshot.mounted_vpks, vec![pak01]);
}
