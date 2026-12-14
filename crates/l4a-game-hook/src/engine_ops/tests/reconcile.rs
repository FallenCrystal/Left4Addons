use l4a_protocol::{
    HookRpcRequest, HookRpcResponse, HotplugApplyOptions, HotplugReloadHints, HotplugVpkScope,
};

use super::{addon_path, pak01_path, scopes, to_strings, MockEngineBackend};
use crate::engine_ops::{vpk_paths_equivalent, HookStateMachine, IN_GAME_SOUNDSCRIPT_RELOAD_CMD};

#[test]
fn in_game_unmount_plus_desired_reorder_reapplies_on_transition() {
    let mut backend = MockEngineBackend::new_in_game("c1m1_hotel");
    backend.server_vanilla_mode = true;
    let (first_vpk, second_vpk, stale_override, pak01) = (
        addon_path("first_skin.vpk"),
        addon_path("second_skin.vpk"),
        addon_path("stale_override.vpk"),
        pak01_path(),
    );

    backend.add_disk_files(&[&first_vpk, &second_vpk, &stale_override]);
    backend.mounted_vpks = to_strings(&[&stale_override, &first_vpk, &second_vpk, &pak01]);

    let mut machine = HookStateMachine::new(backend, true);

    // On a restricted server, unmounting stale_override enters the `has_vpk_mutations` branch
    // with empty `effective_mounts` while updating `desired_enabled_addon_vpks` to [second, first].
    let _ = machine.apply(
        &[&stale_override],
        &[],
        &[&second_vpk, &first_vpk],
        HotplugReloadHints::default(),
        HotplugApplyOptions::default(),
    );

    // Transitioning directly to an unrestricted co-op chapter must reconcile head order to [second, first].
    machine.backend_mut().server_vanilla_mode = false;
    machine
        .backend_mut()
        .set_map_vpks("c1m2_streets", &[&first_vpk, &second_vpk, &pak01]);
    machine.tick_reconcile();
    machine.assert_mounted(&[&second_vpk, &first_vpk, &pak01]);
}

#[test]
fn sound_wave_hotplug_skips_soundemitter_while_soundscript_defers_past_main_menu_and_heals_next_map(
) {
    let mut backend = MockEngineBackend::new_main_menu();
    let wave_pack = addon_path("hometown_sound_part2.vpk");
    let script_pack = addon_path("custom_weapon_soundscripts.vpk");
    backend.add_disk_files(&[&wave_pack, &script_pack]);
    let mut machine = HookStateMachine::new(backend, true);

    // 1. Main Menu download/enable of a pure `.wav`/`.mp3` pack (`has_sounds = true`, `has_soundscripts = false`):
    //    must NEVER execute `cl_soundemitter_reload` at Main Menu OR on subsequent map entry!
    let _ = machine.apply(
        &[],
        &[&wave_pack],
        &[&wave_pack],
        HotplugReloadHints {
            has_sounds: true,
            ..Default::default()
        },
        HotplugApplyOptions::default(),
    );
    machine.backend_mut().enter_game("ch01_jupiter");
    machine.tick_reconcile();
    assert!(
        machine.backend().executed_cmds.is_empty(),
        "pure wave pack hotplugged at Main Menu must not trigger soundemitter reload on map entry"
    );

    // 2. Return to Main Menu and hotplug a real `scripts/game_sounds_*.txt` pack (`has_soundscripts = true`):
    //    Main Menu still must NOT run `cl_soundemitter_reload` (where dormant campaigns like Vienna Calling 2
    //    are mounted), deferring `IN_GAME_SOUNDSCRIPT_RELOAD_CMD` until the player enters `ch01_jupiter`!
    machine.backend_mut().disconnect_to_menu();
    machine.tick_reconcile();
    let _ = machine.apply(
        &[],
        &[&script_pack],
        &[&script_pack, &wave_pack],
        HotplugReloadHints {
            has_soundscripts: true,
            has_scripts_or_hud: true,
            ..Default::default()
        },
        HotplugApplyOptions::default(),
    );
    {
        let b = machine.backend_mut();
        b.enter_game("ch01_jupiter");
        b.is_in_game = false; // Still loading (`m_nSignonState < 6`)
    }
    machine.tick_reconcile();
    assert!(
        machine.backend().executed_cmds.is_empty(),
        "must wait until is_in_game == true before running deferred soundscript reload"
    );
    machine.backend_mut().is_in_game = true;
    machine.tick_reconcile();
    assert_eq!(
        machine.backend().executed_cmds,
        vec![IN_GAME_SOUNDSCRIPT_RELOAD_CMD]
    );

    // 3. If `force_full_reload` runs in-game inside a campaign (e.g. Vienna Calling 2),
    //    returning to Main Menu and entering Chernobyl (`ch01_jupiter`) automatically self-heals
    //    `soundemittersystem.dll` via `IN_GAME_SOUNDSCRIPT_RELOAD_CMD`!
    machine.backend_mut().executed_cmds.clear();
    let _ = machine.apply(
        &[],
        &[],
        &[&script_pack, &wave_pack],
        HotplugReloadHints::full(),
        HotplugApplyOptions::default(),
    );
    assert!(machine
        .backend()
        .executed_cmds
        .contains(&IN_GAME_SOUNDSCRIPT_RELOAD_CMD.to_string()));

    machine.backend_mut().disconnect_to_menu();
    machine.tick_reconcile(); // Main Menu return: must NOT run cl_soundemitter_reload here!

    machine.backend_mut().enter_game("ch01_jupiter");
    machine.tick_reconcile();
    assert_eq!(
        machine.backend().executed_cmds,
        vec![IN_GAME_SOUNDSCRIPT_RELOAD_CMD],
        "entering next campaign after an in-map soundscript reload must self-heal soundemittersystem"
    );
}

#[test]
fn temporary_mode_restore_stays_behind_the_base_pak_after_a_map_change() {
    let mut backend = MockEngineBackend::new_in_game("c1m1_hotel");
    let mode = addon_path("mode.vpk");
    backend.add_disk_file(&mode);
    let pak = backend.mounted_vpks.pop().unwrap();
    backend.mounted_vpks = vec![pak.clone()];
    let mut machine = HookStateMachine::new(backend, true);

    let mut opts = scopes(&[(&mode, HotplugVpkScope::Mode)]);
    opts.temporary_restore = true;
    let _ = machine.apply_ok(&[], &[&mode], &[&mode], HotplugReloadHints::default(), opts);
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &mode
    ));

    machine
        .backend_mut()
        .set_map_vpks("c2m1_highway", &[&pak, &mode]);
    machine.tick_reconcile();
    assert_eq!(machine.backend().mounted_vpks, vec![pak, mode]);
}

#[test]
fn deferred_baseline_captures_restriction_state_on_first_main_thread_tick() {
    let mut backend = MockEngineBackend::new_in_game("c1m1_hotel");
    backend.server_vanilla_mode = true;
    let mut machine = HookStateMachine::new_deferred(backend, true);
    machine.tick_reconcile();
    let HookRpcResponse::Status { snapshot } = machine.handle_request(HookRpcRequest::GetStatus)
    else {
        panic!("expected status snapshot");
    };
    assert!(snapshot.addons_restricted_by_server());
    assert_eq!(snapshot.level_name_short, "c1m1_hotel");
}

#[test]
fn in_game_same_map_restart_and_disabled_unknown_or_selective_unmounts_converge() {
    let mut backend = MockEngineBackend::new_in_game("c1m1_hotel");
    let (old_unknown, campaign, new_skin, pak01) = (
        addon_path("old_mod.vpk"),
        addon_path("camp_a.vpk"),
        addon_path("new_skin.vpk"),
        pak01_path(),
    );
    backend.add_disk_file(&campaign);
    backend.mounted_vpks = to_strings(&[&old_unknown, &campaign, &pak01]);
    let mut machine = HookStateMachine::new(backend, true);

    let opts = scopes(&[
        (&new_skin, HotplugVpkScope::Global),
        (&old_unknown, HotplugVpkScope::Unknown),
        (
            &campaign,
            HotplugVpkScope::Selective {
                maps: vec!["c1m1_hotel".into()],
            },
        ),
    ]);
    let _ = machine.apply_ok(
        &[&old_unknown, &campaign],
        &[&new_skin],
        &[&new_skin],
        HotplugReloadHints {
            has_models: true,
            ..Default::default()
        },
        opts,
    );

    // Simulate same-map restart (`c1m1_hotel -> LoadingMap -> c1m1_hotel`) resetting `m_VPKFiles`!
    machine.backend_mut().is_in_game = false;
    machine.tick_reconcile();
    {
        let b = machine.backend_mut();
        b.is_in_game = true;
        b.mounted_vpks = to_strings(&[&old_unknown, &campaign, &pak01]);
    }
    machine.tick_reconcile();
    machine.assert_mounted(&[&new_skin, &pak01]);

    // Return to Main Menu then immediately reconnect on next tick: unmount happens synchronously!
    machine.backend_mut().is_connected = false;
    machine.backend_mut().is_in_game = false;
    machine.tick_reconcile();
    assert!(!machine
        .backend()
        .mounted_vpks
        .iter()
        .any(|p| p.contains("old_mod")));
}
