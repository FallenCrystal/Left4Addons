use l4a_protocol::{GameSessionPhase, HookRpcResponse, HotplugApplyOptions, HotplugReloadHints};

use super::{addon_path, assert_vpks_eq, pak01_path, to_strings, MockEngineBackend};
use crate::engine_ops::{
    HookStateMachine, MAIN_MENU_EXTRA_RELOAD_CMD, MAIN_MENU_SYNC_CMD,
    MODEL_AND_MAT_RELOAD_PSEUDO_CMD,
};

#[test]
fn unmount_vpks_matches_case_insensitively_and_tracks_session_unmounts() {
    let backend = MockEngineBackend::new_main_menu();
    let mut machine = HookStateMachine::new(backend, true);

    let resp = machine.unmount(
        &[r"\\?\g:/steamlibrary/steamapps/common/left 4 dead 2/left4dead2/addons/OLD_MOD.VPK"],
        true,
        None,
    );
    let HookRpcResponse::Unmounted {
        unmounted_vpks,
        snapshot,
    } = resp
    else {
        panic!("unexpected response: {resp:?}");
    };
    assert_eq!(unmounted_vpks.len(), 1);
    assert_eq!(snapshot.mounted_vpks.len(), 1);
    assert!(snapshot.mounted_vpks[0].ends_with("pak01_dir.vpk"));
    assert_eq!(machine.session_unmounted_vpks().len(), 1);
    assert_eq!(machine.backend().mutation_depth, 0);
    assert_eq!(
        machine.backend().mutation_begins,
        machine.backend().mutation_ends
    );

    // Temporary pre-unmount (`record_session_unmount = false`) must release file locks without
    // poisoning `session_unmounted_vpks` if the subsequent disk mutation is cancelled/rolled back!
    let mut machine2 = HookStateMachine::new(MockEngineBackend::new_in_game("c1m1_hotel"), true);
    let resp2 = machine2.unmount(&[&addon_path("old_mod.vpk")], false, None);
    assert!(matches!(resp2, HookRpcResponse::Unmounted { .. }));
    assert!(
        machine2.session_unmounted_vpks().is_empty(),
        "temporary pre-unmount must not poison session_unmounted_vpks"
    );
}

#[test]
fn main_menu_post_sync_tick_evicts_remounted_dummy_vpks_after_deferred_cbuf_execute() {
    let mut backend = MockEngineBackend::new_main_menu();
    let real_skin = addon_path("new_skin.vpk");
    let dummy_ws = addon_path(r"workshop\12345.vpk");
    let pak01 = pak01_path();
    backend.remove_disk_file(&addon_path("old_mod.vpk"));
    backend.add_disk_file(&dummy_ws);
    let mut machine = HookStateMachine::new(backend, true);

    let _ = machine.apply_ok(
        &[],
        &[&real_skin],
        &[&real_skin],
        HotplugReloadHints::default(),
        HotplugApplyOptions::default(),
    );
    assert!(machine.needs_periodic_reconcile());

    // Simulate real L4D2 `CEngine::Frame -> Cbuf_Execute("update_addon_paths")` running *after*
    // `PollInputState` returns, which re-scans `addons\workshop\*.vpk` and mounts `dummy_ws`!
    machine.backend_mut().mounted_vpks = to_strings(&[&dummy_ws, &real_skin, &pak01]);

    machine.tick_reconcile();
    assert!(!machine.needs_periodic_reconcile());
    machine.assert_mounted(&[&real_skin, &pak01]);
    assert!(
        !machine.backend().is_mounted(&dummy_ws),
        "post-frame reconcile must evict Dummy VPKs remounted by asynchronous update_addon_paths"
    );
}

#[test]
fn main_menu_hotplug_runs_update_addon_paths_and_mounts_ahead_of_pak01() {
    let mut backend = MockEngineBackend::new_main_menu();
    let old_vpk = addon_path("old_mod.vpk");
    let new_vpk = addon_path("new_skin.vpk");
    let pak01 = pak01_path();
    backend.remove_disk_file(&old_vpk);

    let mut machine = HookStateMachine::new(backend, true);

    let (report, snapshot) = machine.apply_ok(
        &[&old_vpk],
        &[&new_vpk],
        &[&new_vpk],
        HotplugReloadHints {
            has_materials: true,
            has_scripts_or_hud: true,
            ..Default::default()
        },
        HotplugApplyOptions::default(),
    );
    assert!(report.applied);
    assert_eq!(report.phase, GameSessionPhase::MainMenu);
    assert!(!report.deferred_to_main_menu);
    assert!(!snapshot.dirty_in_game);
    assert_eq!(report.unmounted_vpks.len(), 1);
    assert_eq!(report.mounted_vpks, vec![new_vpk.clone()]);
    // Verify custom addon VPK is at index 0 AHEAD of pak01_dir.vpk!
    assert_vpks_eq(&snapshot.mounted_vpks, &[&new_vpk, &pak01]);
    for cmd in [
        MAIN_MENU_SYNC_CMD,
        MAIN_MENU_EXTRA_RELOAD_CMD,
        MODEL_AND_MAT_RELOAD_PSEUDO_CMD,
    ] {
        assert!(report.executed_commands.contains(&cmd.into()));
    }
    assert_eq!(machine.backend().models_and_materials_reloaded_count, 1);
    assert_eq!(machine.backend().mutation_depth, 0);
    assert_eq!(machine.backend().render_lock_depth, 0);
}

#[test]
fn main_menu_disabling_all_addons_still_evicts_dummy_vpks_on_reconcile() {
    let mut backend = MockEngineBackend::new_main_menu();
    let dummy_ws = addon_path(r"workshop\99999.vpk");
    let pak01 = pak01_path();
    backend.mounted_vpks = vec![pak01.clone()];
    let mut machine = HookStateMachine::new(backend, true);

    let _ = machine.apply_ok(
        &[],
        &[],
        &[],
        HotplugReloadHints::default(),
        HotplugApplyOptions::default(),
    );
    machine.backend_mut().mounted_vpks = vec![dummy_ws, pak01.clone()];
    machine.tick_reconcile();
    // Post-sync reconcile evicts dummy VPKs even when zero real addons remain enabled.
    let snapshot = machine.current_snapshot();
    assert_eq!(snapshot.mounted_vpks, vec![pak01]);
}
