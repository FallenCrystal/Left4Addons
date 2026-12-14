use l4a_protocol::{
    HookRpcRequest, HookRpcResponse, HotplugApplyOptions, HotplugReloadHints, HotplugVpkScope,
    HotplugVpkScopeEntry,
};

use super::{global_vpk_scopes, MockEngineBackend};
use crate::engine_ops::{
    vpk_paths_equivalent, HookStateMachine, IN_GAME_SOUNDS_RELOAD_CMD,
    MODEL_AND_MAT_RELOAD_PSEUDO_CMD,
};

#[test]
fn versus_vanilla_and_sv_pure_suppress_mounts_evict_on_mode_switch_and_restore_in_coop() {
    let mut backend = MockEngineBackend::new_main_menu();
    let pak01 =
        r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\pak01_dir.vpk".to_string();
    let new_skin = r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\new_skin.vpk"
        .to_string();

    // 1. Default Versus match (`server_vanilla_mode = true`, `game_mode = "versus"`):
    //    `ShouldLoadAddons(1, ...)` leaves only `pak01_dir.vpk` mounted.
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name = "maps/c1m1_hotel.bsp".to_string();
    backend.level_name_short = "c1m1_hotel".to_string();
    backend.server_vanilla_mode = true;
    backend.game_mode = "versus".to_string();
    backend.mounted_vpks = vec![pak01.clone()];

    let mut machine = HookStateMachine::new(backend, true);
    let resp = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![],
        mount_vpks: vec![new_skin.clone()],
        desired_enabled_addon_vpks: vec![new_skin.clone()],
        hints: HotplugReloadHints {
            has_models: true,
            has_materials: true,
            has_sounds: true,
            has_scripts_or_hud: true,
            ..Default::default()
        },
        options: global_vpk_scopes(&[&new_skin]),
    });

    match resp {
        HookRpcResponse::HotplugApplied { report, snapshot } => {
            assert!(snapshot.addons_restricted_by_server());
            assert!(snapshot.server_vanilla_mode);
            assert_eq!(snapshot.game_mode, "versus");
            assert!(report.mounted_vpks.is_empty());
            assert_eq!(snapshot.mounted_vpks, vec![pak01.clone()]);
            // No VPK was mounted or unmounted, so no pointless model/sound reload hitch ran!
            assert!(report.executed_commands.is_empty());
            assert_eq!(machine.backend().models_and_materials_reloaded_count, 0);
            assert!(report.deferred_to_main_menu);
            assert!(snapshot.dirty_in_game);
            assert!(report
                .warnings
                .iter()
                .any(|w| w.contains("serverRestrictedModeNamed") && w.contains("versus")));
        }
        other => panic!("unexpected response: {other:?}"),
    }

    // 2. Chapter transition inside Versus (`c1m1_hotel` -> `c1m2_streets`):
    //    `new_skin` MUST remain unmounted even though `dirty_in_game` is true!
    {
        let b = machine.backend_mut();
        b.level_name = "maps/c1m2_streets.bsp".to_string();
        b.level_name_short = "c1m2_streets".to_string();
    }
    machine.tick_reconcile();
    assert_eq!(machine.backend().mounted_vpks, vec![pak01.clone()]);
    assert_eq!(machine.backend().models_and_materials_reloaded_count, 0);

    // 3. Server switches mode to unrestricted Coop (`server_vanilla_mode = false`, `sv_pure = 0`)
    //    on the SAME map (`c1m2_streets`): `tick_reconcile` automatically mounts `new_skin`!
    {
        let b = machine.backend_mut();
        b.server_vanilla_mode = false;
        b.game_mode = "coop".to_string();
    }
    machine.tick_reconcile();
    assert_eq!(machine.backend().mounted_vpks.len(), 2);
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &new_skin
    ));
    assert_eq!(machine.backend().models_and_materials_reloaded_count, 1);

    // 4. Server activates `sv_pure 2`: `tick_reconcile` immediately evicts `new_skin` and flushes models!
    {
        let b = machine.backend_mut();
        b.sv_pure_level = 2;
    }
    machine.tick_reconcile();
    assert_eq!(machine.backend().mounted_vpks, vec![pak01]);
    assert_eq!(machine.backend().models_and_materials_reloaded_count, 2);
}

#[test]
fn restriction_changes_evict_hot_mounted_skins_and_keep_the_active_campaign() {
    let mut backend = MockEngineBackend::new_main_menu();
    let campaign = format!(r"{}\addons\campaign.vpk", backend.mod_dir);
    let skin = format!(r"{}\addons\skin.vpk", backend.mod_dir);
    backend.mounted_vpks[0] = campaign.clone();
    backend.add_disk_file(&campaign);
    backend.add_disk_file(&skin);
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name_short = "custom_chapter".into();
    let mut machine = HookStateMachine::new(backend, true);

    machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: vec![campaign.clone(), skin.clone()],
        desired_enabled_addon_vpks: vec![campaign.clone(), skin.clone()],
        hints: HotplugReloadHints::full(),
        options: global_vpk_scopes(&[&skin]),
    });
    assert!(machine
        .backend()
        .mounted_vpks
        .iter()
        .any(|path| vpk_paths_equivalent(path, &skin)));

    machine.backend_mut().server_vanilla_mode = true;
    machine.tick_reconcile();
    let mounted = &machine.backend().mounted_vpks;
    assert!(mounted
        .iter()
        .any(|path| vpk_paths_equivalent(path, &campaign)));
    assert!(mounted
        .iter()
        .all(|path| !vpk_paths_equivalent(path, &skin)));

    machine.backend_mut().server_vanilla_mode = false;
    machine.tick_reconcile();
    assert!(machine
        .backend()
        .mounted_vpks
        .iter()
        .any(|path| vpk_paths_equivalent(path, &skin)));
}

#[test]
fn restrictions_evict_a_mounted_skin_omitted_from_the_latest_desired_list() {
    let mut backend = MockEngineBackend::new_main_menu();
    let skin = format!(r"{}\addons\new_skin.vpk", backend.mod_dir);
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name_short = "c1m1_hotel".into();
    let mut machine = HookStateMachine::new(backend, true);

    machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: vec![skin.clone()],
        desired_enabled_addon_vpks: vec![skin.clone()],
        hints: HotplugReloadHints::default(),
        options: global_vpk_scopes(&[&skin]),
    });
    machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: Vec::new(),
        desired_enabled_addon_vpks: Vec::new(),
        hints: HotplugReloadHints::default(),
        options: HotplugApplyOptions::default(),
    });
    assert!(machine.desired_enabled_addon_vpks().is_empty());
    assert!(machine
        .backend()
        .mounted_vpks
        .iter()
        .any(|path| vpk_paths_equivalent(path, &skin)));

    machine.backend_mut().sv_pure_level = 2;
    machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: Vec::new(),
        desired_enabled_addon_vpks: Vec::new(),
        hints: HotplugReloadHints::default(),
        options: HotplugApplyOptions::default(),
    });
    machine.tick_reconcile();
    assert!(machine
        .backend()
        .mounted_vpks
        .iter()
        .all(|path| !vpk_paths_equivalent(path, &skin)));

    machine.backend_mut().sv_pure_level = 0;
    machine.backend_mut().level_name_short = "c1m2_streets".into();
    machine.tick_reconcile();
    assert!(machine
        .backend()
        .mounted_vpks
        .iter()
        .all(|path| !vpk_paths_equivalent(path, &skin)));
}

#[test]
fn full_sync_keeps_tracking_a_custom_directory_override_mounted_at_the_menu() {
    let mut backend = MockEngineBackend::new_main_menu();
    let campaign = format!(r"{}\addons\campaign.vpk", backend.mod_dir);
    let skin = String::from(r"G:\MyAddons\custom_skin.vpk");
    backend.mounted_vpks[0] = campaign.clone();
    backend.add_disk_file(&campaign);
    backend.add_disk_file(&skin);
    let mut machine = HookStateMachine::new(backend, true);

    let desired = vec![skin.clone(), campaign.clone()];
    machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: vec![skin.clone()],
        desired_enabled_addon_vpks: desired.clone(),
        hints: HotplugReloadHints::default(),
        options: global_vpk_scopes(&[&skin]),
    });
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &skin
    ));

    let backend = machine.backend_mut();
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name_short = "custom_chapter".into();
    machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: desired.clone(),
        desired_enabled_addon_vpks: desired,
        hints: HotplugReloadHints::full(),
        options: HotplugApplyOptions::default(),
    });
    machine.backend_mut().sv_pure_level = 2;
    machine.tick_reconcile();
    let mounted = &machine.backend().mounted_vpks;
    assert!(mounted
        .iter()
        .any(|path| vpk_paths_equivalent(path, &campaign)));
    assert!(mounted
        .iter()
        .all(|path| !vpk_paths_equivalent(path, &skin)));

    machine.backend_mut().sv_pure_level = 0;
    machine.tick_reconcile();
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &skin
    ));
}

#[test]
fn restriction_evicts_an_existing_global_mount_without_replaying_it_as_an_override() {
    let mut backend = MockEngineBackend::new_main_menu();
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name_short = "c1m1_hotel".into();
    let skin = backend.mounted_vpks[0].clone();
    let mut machine = HookStateMachine::new(backend, true);
    machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: vec![skin.clone()],
        desired_enabled_addon_vpks: vec![skin.clone()],
        hints: HotplugReloadHints::full(),
        options: global_vpk_scopes(&[&skin]),
    });
    machine.backend_mut().sv_pure_level = 2;
    machine.tick_reconcile();
    assert!(machine
        .backend()
        .mounted_vpks
        .iter()
        .all(|path| !vpk_paths_equivalent(path, &skin)));

    machine.backend_mut().sv_pure_level = 0;
    machine.tick_reconcile();
    assert!(machine
        .backend()
        .mounted_vpks
        .iter()
        .all(|path| !vpk_paths_equivalent(path, &skin)));
}

#[test]
fn restrict_addons_preserves_an_active_mode_until_strict_purity_disallows_it() {
    let mut backend = MockEngineBackend::new_main_menu();
    let mode = String::from(r"G:\CustomAddons\mode.vpk");
    backend.add_disk_file(&mode);
    let mut machine = HookStateMachine::new(backend, true);
    machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: vec![mode.clone()],
        desired_enabled_addon_vpks: vec![mode.clone()],
        hints: HotplugReloadHints::default(),
        options: HotplugApplyOptions {
            vpk_scopes: vec![HotplugVpkScopeEntry {
                path: mode.clone(),
                scope: HotplugVpkScope::Mode,
            }],
            ..Default::default()
        },
    });
    let live = machine.backend_mut();
    live.is_connected = true;
    live.is_in_game = true;
    live.level_name_short = "c1m1_hotel".into();
    live.game_mode = "custom_mutation".into();
    machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: Vec::new(),
        desired_enabled_addon_vpks: vec![mode.clone()],
        hints: HotplugReloadHints::default(),
        options: HotplugApplyOptions::default(),
    });
    machine.backend_mut().server_vanilla_mode = true;
    machine.tick_reconcile();
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &mode
    ));

    machine.backend_mut().sv_pure_level = 2;
    machine.tick_reconcile();
    assert!(machine
        .backend()
        .mounted_vpks
        .iter()
        .all(|path| !vpk_paths_equivalent(path, &mode)));
}

#[test]
fn strict_purity_evicts_a_native_mode_and_restores_only_the_external_skin_afterward() {
    let mut backend = MockEngineBackend::new_main_menu();
    let mode = format!(r"{}\addons\mode.vpk", backend.mod_dir);
    let skin = String::from(r"G:\CustomAddons\skin.vpk");
    let pak = backend.mounted_vpks.pop().unwrap();
    backend.mounted_vpks = vec![mode.clone(), skin.clone(), pak.clone()];
    backend.add_disk_file(&mode);
    backend.add_disk_file(&skin);
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name_short = "c1m1_hotel".into();
    let mut machine = HookStateMachine::new(backend, true);
    let mut options = global_vpk_scopes(&[&skin]);
    options.vpk_scopes.push(HotplugVpkScopeEntry {
        path: mode.clone(),
        scope: HotplugVpkScope::Mode,
    });
    let resp = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: vec![mode.clone(), skin.clone()],
        desired_enabled_addon_vpks: vec![mode.clone(), skin.clone()],
        hints: HotplugReloadHints::full(),
        options,
    });
    assert!(matches!(resp, HookRpcResponse::HotplugApplied { .. }));

    machine.backend_mut().sv_pure_level = 2;
    machine.tick_reconcile();
    assert_eq!(machine.backend().mounted_vpks, vec![pak.clone()]);

    machine.backend_mut().sv_pure_level = 0;
    machine.tick_reconcile();
    let mounted = &machine.backend().mounted_vpks;
    assert_eq!(mounted.len(), 2);
    assert!(vpk_paths_equivalent(&mounted[0], &skin));
    assert_eq!(mounted[1], pak);
}

#[test]
fn restricted_sync_reloads_assets_after_an_earlier_active_unmount() {
    let mut backend = MockEngineBackend::new_main_menu();
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name_short = "c1m1_hotel".into();
    backend.sv_pure_level = 2;
    let mut machine = HookStateMachine::new(backend, true);
    let response = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: Vec::new(),
        desired_enabled_addon_vpks: Vec::new(),
        hints: HotplugReloadHints {
            has_models: true,
            has_sounds: true,
            ..Default::default()
        },
        options: HotplugApplyOptions {
            pre_unmount_applied: true,
            ..Default::default()
        },
    });
    let HookRpcResponse::HotplugApplied { report, .. } = response else {
        panic!("unexpected response: {response:?}")
    };
    assert!(report.unmounted_vpks.is_empty());
    assert!(report.mounted_vpks.is_empty());
    assert!(report
        .executed_commands
        .contains(&MODEL_AND_MAT_RELOAD_PSEUDO_CMD.into()));
    assert!(report
        .executed_commands
        .contains(&IN_GAME_SOUNDS_RELOAD_CMD.into()));
    assert_eq!(machine.backend().models_and_materials_reloaded_count, 1);
}

#[test]
fn restrictions_preserve_external_campaign_packs_and_restore_an_enabled_menu_skin() {
    let mut backend = MockEngineBackend::new_main_menu();
    let campaign = String::from(r"G:\CustomAddons\campaign.vpk");
    let companion = String::from(r"G:\CustomAddons\campaign_content.vpk");
    let skin = String::from(r"G:\CustomAddons\skin.vpk");
    let desired = vec![skin.clone(), campaign.clone(), companion.clone()];
    for path in &desired {
        backend.add_disk_file(path);
    }
    let mut menu_options = global_vpk_scopes(&[&skin]);
    for path in [&campaign, &companion] {
        menu_options.vpk_scopes.push(HotplugVpkScopeEntry {
            path: path.clone(),
            scope: HotplugVpkScope::Selective {
                maps: vec!["custom_chapter".into()],
            },
        });
    }
    let mut machine = HookStateMachine::new(backend, true);
    machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: desired.clone(),
        desired_enabled_addon_vpks: desired.clone(),
        hints: HotplugReloadHints::default(),
        options: menu_options,
    });

    let backend = machine.backend_mut();
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name_short = "custom_chapter".into();
    machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: Vec::new(),
        mount_vpks: Vec::new(),
        desired_enabled_addon_vpks: desired,
        hints: HotplugReloadHints::default(),
        options: HotplugApplyOptions::default(),
    });
    machine.backend_mut().sv_pure_level = 2;
    machine.backend_mut().is_in_game = false;
    machine.tick_reconcile();
    assert!(machine
        .backend()
        .mounted_vpks
        .iter()
        .any(|path| vpk_paths_equivalent(path, &campaign)));
    machine.backend_mut().is_in_game = true;
    machine.tick_reconcile();
    assert!(machine
        .backend()
        .mounted_vpks
        .iter()
        .any(|path| vpk_paths_equivalent(path, &campaign)));
    assert!(machine
        .backend()
        .mounted_vpks
        .iter()
        .any(|path| vpk_paths_equivalent(path, &companion)));
    assert!(!machine
        .backend()
        .mounted_vpks
        .iter()
        .any(|path| vpk_paths_equivalent(path, &skin)));

    machine.backend_mut().level_name_short = "c1m1_hotel".into();
    machine.tick_reconcile();
    assert!(machine
        .backend()
        .mounted_vpks
        .iter()
        .all(|path| !vpk_paths_equivalent(path, &campaign)
            && !vpk_paths_equivalent(path, &companion)));

    machine.backend_mut().sv_pure_level = 0;
    machine.tick_reconcile();
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &skin
    ));
    assert!(machine
        .backend()
        .mounted_vpks
        .iter()
        .all(|path| !vpk_paths_equivalent(path, &campaign)
            && !vpk_paths_equivalent(path, &companion)));
}

#[test]
fn session_mode_override_restores_when_strict_purity_clears() {
    let mut backend = MockEngineBackend::new_main_menu();
    let pak = backend.mounted_vpks.pop().unwrap();
    let mode = r"G:\CustomAddons\coop_mode.vpk".to_string();
    backend.add_disk_file(&mode);
    backend.is_connected = true;
    backend.is_in_game = true;
    backend.level_name_short = "c1m1_hotel".into();
    backend.mounted_vpks = vec![pak.clone()];
    let mut machine = HookStateMachine::new(backend, true);

    let _ = machine.handle_request(HookRpcRequest::ApplyHotplug {
        unmount_vpks: vec![],
        mount_vpks: vec![mode.clone()],
        desired_enabled_addon_vpks: vec![mode.clone()],
        hints: HotplugReloadHints::default(),
        options: HotplugApplyOptions {
            vpk_scopes: vec![HotplugVpkScopeEntry {
                path: mode.clone(),
                scope: HotplugVpkScope::Mode,
            }],
            ..Default::default()
        },
    });
    machine.backend_mut().sv_pure_level = 2;
    machine.tick_reconcile();
    assert_eq!(machine.backend().mounted_vpks, vec![pak.clone()]);

    machine.backend_mut().sv_pure_level = 0;
    machine.tick_reconcile();
    assert_eq!(machine.backend().mounted_vpks.len(), 2);
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        &mode
    ));
}
