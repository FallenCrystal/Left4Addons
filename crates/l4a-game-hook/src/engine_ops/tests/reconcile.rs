use l4a_protocol::{
    HookRpcRequest, HookRpcResponse, HotplugApplyOptions, HotplugReloadHints, HotplugVpkScope,
    HotplugVpkScopeEntry,
};

use super::{global_vpk_scopes, MockEngineBackend};
use crate::engine_ops::{vpk_paths_equivalent, HookStateMachine, IN_GAME_SOUNDSCRIPT_RELOAD_CMD};

#[test]
fn in_game_unmount_plus_desired_reorder_reapplies_on_transition() {
    let mut backend = MockEngineBackend::new_main_menu();
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.server_vanilla_mode = true;
    backend.level_name = "maps/c1m1_hotel.bsp".to_string();
    backend.level_name_short = "c1m1_hotel".to_string();

    let first_vpk =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\first_skin.vpk"
            .to_string();
    let second_vpk =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\second_skin.vpk"
            .to_string();
    let stale_override =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\stale_override.vpk"
            .to_string();
    let pak01 =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\pak01_dir.vpk".to_string();

    backend.add_disk_file(&first_vpk);
    backend.add_disk_file(&second_vpk);
    backend.add_disk_file(&stale_override);
    backend.mounted_vpks = vec![
        stale_override.clone(),
        first_vpk.clone(),
        second_vpk.clone(),
        pak01.clone(),
    ];

    let mut machine = HookStateMachine::new(backend, true);

    // On a restricted server, unmounting stale_override enters the `has_vpk_mutations` branch
    // with empty `effective_mounts` while updating `desired_enabled_addon_vpks` to [second, first].
    let _ = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![stale_override],
        mount_vpks: vec![],
        desired_enabled_addon_vpks: vec![second_vpk.clone(), first_vpk.clone()],
        hints: HotplugReloadHints::default(),
        options: HotplugApplyOptions::default(),
    });

    // Transitioning directly to an unrestricted co-op chapter must reconcile head order to [second, first].
    {
        let b = machine.backend_mut();
        b.server_vanilla_mode = false;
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
fn sound_wave_hotplug_skips_soundemitter_while_soundscript_defers_past_main_menu_and_heals_next_map(
) {
    let backend = MockEngineBackend::new_main_menu();
    let mut machine = HookStateMachine::new(backend, true);

    let wave_pack =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\hometown_sound_part2.vpk"
            .to_string();
    let script_pack =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\custom_weapon_soundscripts.vpk"
            .to_string();
    machine.backend_mut().add_disk_file(&wave_pack);
    machine.backend_mut().add_disk_file(&script_pack);

    // 1. Main Menu download/enable of a pure `.wav`/`.mp3` pack (`has_sounds = true`, `has_soundscripts = false`):
    //    must NEVER execute `cl_soundemitter_reload` at Main Menu OR on subsequent map entry!
    let _ = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![],
        mount_vpks: vec![wave_pack.clone()],
        desired_enabled_addon_vpks: vec![wave_pack.clone()],
        hints: HotplugReloadHints {
            has_sounds: true,
            ..Default::default()
        },
        options: HotplugApplyOptions::default(),
    });
    {
        let b = machine.backend_mut();
        b.executed_cmds.clear();
        b.is_connected = true;
        b.is_in_game = true;
        b.level_name = "maps/ch01_jupiter.bsp".to_string();
        b.level_name_short = "ch01_jupiter".to_string();
    }
    machine.tick_reconcile();
    assert!(
        machine.backend().executed_cmds.is_empty(),
        "pure wave pack hotplugged at Main Menu must not trigger soundemitter reload on map entry"
    );

    // 2. Return to Main Menu and hotplug a real `scripts/game_sounds_*.txt` pack (`has_soundscripts = true`):
    //    Main Menu still must NOT run `cl_soundemitter_reload` (where dormant campaigns like Vienna Calling 2
    //    are mounted), deferring `IN_GAME_SOUNDSCRIPT_RELOAD_CMD` until the player enters `ch01_jupiter`!
    {
        let b = machine.backend_mut();
        b.is_connected = false;
        b.is_in_game = false;
        b.level_name.clear();
        b.level_name_short.clear();
        b.executed_cmds.clear();
    }
    machine.tick_reconcile();
    let _ = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![],
        mount_vpks: vec![script_pack.clone()],
        desired_enabled_addon_vpks: vec![script_pack.clone(), wave_pack.clone()],
        hints: HotplugReloadHints {
            has_soundscripts: true,
            has_scripts_or_hud: true,
            ..Default::default()
        },
        options: HotplugApplyOptions::default(),
    });
    {
        let b = machine.backend_mut();
        b.executed_cmds.clear();
        b.is_connected = true;
        b.is_in_game = false; // Still loading (`m_nSignonState < 6`)
        b.level_name = "maps/ch01_jupiter.bsp".to_string();
        b.level_name_short = "ch01_jupiter".to_string();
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
    let _ = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![],
        mount_vpks: vec![],
        desired_enabled_addon_vpks: vec![script_pack, wave_pack],
        hints: HotplugReloadHints::full(),
        options: HotplugApplyOptions::default(),
    });
    assert!(machine
        .backend()
        .executed_cmds
        .contains(&IN_GAME_SOUNDSCRIPT_RELOAD_CMD.to_string()));

    {
        let b = machine.backend_mut();
        b.is_connected = false;
        b.is_in_game = false;
        b.level_name.clear();
        b.level_name_short.clear();
        b.executed_cmds.clear();
    }
    machine.tick_reconcile(); // Main Menu return: must NOT run cl_soundemitter_reload here!

    {
        let b = machine.backend_mut();
        b.executed_cmds.clear();
        b.is_connected = true;
        b.is_in_game = true;
        b.level_name = "maps/ch01_jupiter.bsp".to_string();
        b.level_name_short = "ch01_jupiter".to_string();
    }
    machine.tick_reconcile();
    assert_eq!(
        machine.backend().executed_cmds,
        vec![IN_GAME_SOUNDSCRIPT_RELOAD_CMD],
        "entering next campaign after an in-map soundscript reload must self-heal soundemittersystem"
    );
}

#[test]
fn temporary_mode_restore_stays_behind_the_base_pak_after_a_map_change() {
    let mut backend = MockEngineBackend::new_main_menu();
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name_short = "c1m1_hotel".into();
    let mode = format!(r"{}\addons\mode.vpk", backend.mod_dir);
    backend.add_disk_file(&mode);
    let pak = backend.mounted_vpks.pop().unwrap();
    backend.mounted_vpks = vec![pak.clone()];
    let mut machine = HookStateMachine::new(backend, true);

    machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: vec![mode.clone()],
        desired_enabled_addon_vpks: vec![mode.clone()],
        hints: HotplugReloadHints::default(),
        options: HotplugApplyOptions {
            temporary_restore: true,
            vpk_scopes: vec![HotplugVpkScopeEntry {
                path: mode.clone(),
                scope: HotplugVpkScope::Mode,
            }],
            ..Default::default()
        },
    });
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &mode
    ));

    machine.backend_mut().level_name_short = "c2m1_highway".into();
    machine.backend_mut().mounted_vpks = vec![pak.clone(), mode.clone()];
    machine.tick_reconcile();
    assert_eq!(machine.backend().mounted_vpks, vec![pak, mode]);
}

#[test]
fn deferred_baseline_captures_restriction_state_on_first_main_thread_tick() {
    let mut backend = MockEngineBackend::new_main_menu();
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name_short = "c1m1_hotel".into();
    backend.server_vanilla_mode = true;
    let mut machine = HookStateMachine::new_deferred(backend, true);
    machine.tick_reconcile();
    let resp = machine.handle_request(HookRpcRequest::GetStatus);
    let HookRpcResponse::Status { snapshot } = resp else {
        panic!("expected status snapshot");
    };
    assert!(snapshot.addons_restricted_by_server());
    assert_eq!(snapshot.level_name_short, "c1m1_hotel");
}

#[test]
fn in_game_same_map_restart_and_disabled_unknown_or_selective_unmounts_converge() {
    let mut backend = MockEngineBackend::new_main_menu();
    let old_unknown =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\old_mod.vpk".to_string();
    let campaign =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\camp_a.vpk".to_string();
    let new_skin = r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\new_skin.vpk"
        .to_string();
    let pak01 =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\pak01_dir.vpk".to_string();
    backend.add_disk_file(&campaign);
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name = "maps/c1m1_hotel.bsp".into();
    backend.level_name_short = "c1m1_hotel".into();
    backend.mounted_vpks = vec![old_unknown.clone(), campaign.clone(), pak01.clone()];
    let mut machine = HookStateMachine::new(backend, true);

    let mut opts = global_vpk_scopes(&[&new_skin]);
    opts.vpk_scopes.push(HotplugVpkScopeEntry {
        path: old_unknown.clone(),
        scope: HotplugVpkScope::Unknown,
    });
    opts.vpk_scopes.push(HotplugVpkScopeEntry {
        path: campaign.clone(),
        scope: HotplugVpkScope::Selective {
            maps: vec!["c1m1_hotel".into()],
        },
    });
    let _ = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![old_unknown.clone(), campaign.clone()],
        mount_vpks: vec![new_skin.clone()],
        desired_enabled_addon_vpks: vec![new_skin.clone()],
        hints: HotplugReloadHints {
            has_models: true,
            ..Default::default()
        },
        options: opts,
    });

    // Simulate same-map restart (`c1m1_hotel -> LoadingMap -> c1m1_hotel`) resetting `m_VPKFiles`!
    machine.backend_mut().is_in_game = false;
    machine.tick_reconcile();
    {
        let b = machine.backend_mut();
        b.is_in_game = true;
        b.mounted_vpks = vec![old_unknown, campaign, pak01.clone()];
    }
    machine.tick_reconcile();
    assert_eq!(machine.backend().mounted_vpks.len(), 2);
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &new_skin
    ));
    assert_eq!(machine.backend().mounted_vpks[1], pak01);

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
