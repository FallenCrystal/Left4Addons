use l4a_protocol::{HotplugApplyOptions, HotplugReloadHints, HotplugVpkScope};

use super::{addon_path, global_vpk_scopes, pak01_path, scopes, to_strings, MockEngineBackend};
use crate::engine_ops::{
    vpk_paths_equivalent, HookStateMachine, IN_GAME_SOUNDS_RELOAD_CMD,
    MODEL_AND_MAT_RELOAD_PSEUDO_CMD,
};

#[test]
fn versus_vanilla_and_sv_pure_suppress_mounts_evict_on_mode_switch_and_restore_in_coop() {
    let mut backend = MockEngineBackend::new_in_game("c1m1_hotel");
    let pak01 = pak01_path();
    let new_skin = addon_path("new_skin.vpk");

    // 1. Default Versus match (`server_vanilla_mode = true`, `game_mode = "versus"`):
    //    `ShouldLoadAddons(1, ...)` leaves only `pak01_dir.vpk` mounted.
    backend.server_vanilla_mode = true;
    backend.game_mode = "versus".to_string();
    backend.mounted_vpks = vec![pak01.clone()];

    let mut machine = HookStateMachine::new(backend, true);
    let (report, snapshot) = machine.apply_ok(
        &[],
        &[&new_skin],
        &[&new_skin],
        HotplugReloadHints {
            has_models: true,
            has_materials: true,
            has_sounds: true,
            has_scripts_or_hud: true,
            ..Default::default()
        },
        global_vpk_scopes(&[&new_skin]),
    );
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

    // 2. Chapter transition inside Versus (`c1m1_hotel` -> `c1m2_streets`):
    //    `new_skin` MUST remain unmounted even though `dirty_in_game` is true!
    machine.backend_mut().set_map("c1m2_streets");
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
    machine.assert_mounted(&[&new_skin, &pak01]);
    assert_eq!(machine.backend().models_and_materials_reloaded_count, 1);

    // 4. Server activates `sv_pure 2`: `tick_reconcile` immediately evicts `new_skin` and flushes models!
    machine.backend_mut().sv_pure_level = 2;
    machine.tick_reconcile();
    assert_eq!(machine.backend().mounted_vpks, vec![pak01]);
    assert_eq!(machine.backend().models_and_materials_reloaded_count, 2);
}

#[test]
fn restriction_changes_evict_hot_mounted_skins_and_keep_the_active_campaign() {
    let mut backend = MockEngineBackend::new_in_game("custom_chapter");
    let campaign = addon_path("campaign.vpk");
    let skin = addon_path("skin.vpk");
    backend.mounted_vpks[0] = campaign.clone();
    backend.add_disk_files(&[&campaign, &skin]);
    let mut machine = HookStateMachine::new(backend, true);

    let _ = machine.apply_ok(
        &[],
        &[&campaign, &skin],
        &[&campaign, &skin],
        HotplugReloadHints::full(),
        global_vpk_scopes(&[&skin]),
    );
    assert!(machine.backend().is_mounted(&skin));

    machine.backend_mut().server_vanilla_mode = true;
    machine.tick_reconcile();
    assert!(machine.backend().is_mounted(&campaign));
    assert!(!machine.backend().is_mounted(&skin));

    machine.backend_mut().server_vanilla_mode = false;
    machine.tick_reconcile();
    assert!(machine.backend().is_mounted(&skin));
}

#[test]
fn restrictions_evict_a_mounted_skin_omitted_from_the_latest_desired_list() {
    let backend = MockEngineBackend::new_in_game("c1m1_hotel");
    let skin = addon_path("new_skin.vpk");
    let mut machine = HookStateMachine::new(backend, true);

    let _ = machine.apply_ok(
        &[],
        &[&skin],
        &[&skin],
        HotplugReloadHints::default(),
        global_vpk_scopes(&[&skin]),
    );
    let _ = machine.apply_ok(
        &[],
        &[],
        &[],
        HotplugReloadHints::default(),
        HotplugApplyOptions::default(),
    );
    assert!(machine.desired_enabled_addon_vpks().is_empty());
    assert!(machine.backend().is_mounted(&skin));

    machine.backend_mut().sv_pure_level = 2;
    let _ = machine.apply_ok(
        &[],
        &[],
        &[],
        HotplugReloadHints::default(),
        HotplugApplyOptions::default(),
    );
    machine.tick_reconcile();
    assert!(!machine.backend().is_mounted(&skin));

    machine.backend_mut().sv_pure_level = 0;
    machine.backend_mut().level_name_short = "c1m2_streets".into();
    machine.tick_reconcile();
    assert!(!machine.backend().is_mounted(&skin));
}

#[test]
fn full_sync_keeps_tracking_a_custom_directory_override_mounted_at_the_menu() {
    let mut backend = MockEngineBackend::new_main_menu();
    let campaign = addon_path("campaign.vpk");
    let skin = r"G:\MyAddons\custom_skin.vpk";
    backend.mounted_vpks[0] = campaign.clone();
    backend.add_disk_files(&[&campaign, skin]);
    let mut machine = HookStateMachine::new(backend, true);

    let desired = [skin, campaign.as_str()];
    let _ = machine.apply_ok(
        &[],
        &[skin],
        &desired,
        HotplugReloadHints::default(),
        global_vpk_scopes(&[skin]),
    );
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        skin
    ));

    machine.backend_mut().enter_game("custom_chapter");
    let _ = machine.apply_ok(
        &[],
        &desired,
        &desired,
        HotplugReloadHints::full(),
        HotplugApplyOptions::default(),
    );
    machine.backend_mut().sv_pure_level = 2;
    machine.tick_reconcile();
    assert!(machine.backend().is_mounted(&campaign));
    assert!(!machine.backend().is_mounted(skin));

    machine.backend_mut().sv_pure_level = 0;
    machine.tick_reconcile();
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        skin
    ));
}

#[test]
fn restriction_evicts_an_existing_global_mount_without_replaying_it_as_an_override() {
    let backend = MockEngineBackend::new_in_game("c1m1_hotel");
    let skin = backend.mounted_vpks[0].clone();
    let mut machine = HookStateMachine::new(backend, true);
    let _ = machine.apply_ok(
        &[],
        &[&skin],
        &[&skin],
        HotplugReloadHints::full(),
        global_vpk_scopes(&[&skin]),
    );
    machine.backend_mut().sv_pure_level = 2;
    machine.tick_reconcile();
    assert!(!machine.backend().is_mounted(&skin));

    machine.backend_mut().sv_pure_level = 0;
    machine.tick_reconcile();
    assert!(!machine.backend().is_mounted(&skin));
}

#[test]
fn restrict_addons_preserves_an_active_mode_until_strict_purity_disallows_it() {
    let mut backend = MockEngineBackend::new_main_menu();
    let mode = r"G:\CustomAddons\mode.vpk";
    backend.add_disk_file(mode);
    let mut machine = HookStateMachine::new(backend, true);
    let _ = machine.apply_ok(
        &[],
        &[mode],
        &[mode],
        HotplugReloadHints::default(),
        scopes(&[(mode, HotplugVpkScope::Mode)]),
    );
    {
        let live = machine.backend_mut();
        live.enter_game("c1m1_hotel");
        live.game_mode = "custom_mutation".into();
    }
    let _ = machine.apply_ok(
        &[],
        &[],
        &[mode],
        HotplugReloadHints::default(),
        HotplugApplyOptions::default(),
    );
    machine.backend_mut().server_vanilla_mode = true;
    machine.tick_reconcile();
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        mode
    ));

    machine.backend_mut().sv_pure_level = 2;
    machine.tick_reconcile();
    assert!(!machine.backend().is_mounted(mode));
}

#[test]
fn strict_purity_evicts_a_native_mode_and_restores_only_the_external_skin_afterward() {
    let mut backend = MockEngineBackend::new_in_game("c1m1_hotel");
    let mode = addon_path("mode.vpk");
    let skin = r"G:\CustomAddons\skin.vpk";
    let pak = backend.mounted_vpks.pop().unwrap();
    backend.mounted_vpks = to_strings(&[&mode, skin, &pak]);
    backend.add_disk_files(&[&mode, skin]);
    let mut machine = HookStateMachine::new(backend, true);
    let _ = machine.apply_ok(
        &[],
        &[&mode, skin],
        &[&mode, skin],
        HotplugReloadHints::full(),
        scopes(&[
            (skin, HotplugVpkScope::Global),
            (&mode, HotplugVpkScope::Mode),
        ]),
    );

    machine.backend_mut().sv_pure_level = 2;
    machine.tick_reconcile();
    assert_eq!(machine.backend().mounted_vpks, vec![pak.clone()]);

    machine.backend_mut().sv_pure_level = 0;
    machine.tick_reconcile();
    machine.assert_mounted(&[skin, &pak]);
}

#[test]
fn restricted_sync_reloads_assets_after_an_earlier_active_unmount() {
    let mut backend = MockEngineBackend::new_in_game("c1m1_hotel");
    backend.sv_pure_level = 2;
    let mut machine = HookStateMachine::new(backend, true);
    let (report, _) = machine.apply_ok(
        &[],
        &[],
        &[],
        HotplugReloadHints {
            has_models: true,
            has_sounds: true,
            ..Default::default()
        },
        HotplugApplyOptions {
            pre_unmount_applied: true,
            ..Default::default()
        },
    );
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
    let campaign = r"G:\CustomAddons\campaign.vpk";
    let companion = r"G:\CustomAddons\campaign_content.vpk";
    let skin = r"G:\CustomAddons\skin.vpk";
    let desired = [skin, campaign, companion];
    backend.add_disk_files(&desired);
    let selective = HotplugVpkScope::Selective {
        maps: vec!["custom_chapter".into()],
    };
    let mut machine = HookStateMachine::new(backend, true);
    let _ = machine.apply_ok(
        &[],
        &desired,
        &desired,
        HotplugReloadHints::default(),
        scopes(&[
            (skin, HotplugVpkScope::Global),
            (campaign, selective.clone()),
            (companion, selective),
        ]),
    );

    machine.backend_mut().enter_game("custom_chapter");
    let _ = machine.apply_ok(
        &[],
        &[],
        &desired,
        HotplugReloadHints::default(),
        HotplugApplyOptions::default(),
    );
    machine.backend_mut().sv_pure_level = 2;
    machine.backend_mut().is_in_game = false;
    machine.tick_reconcile();
    assert!(machine.backend().is_mounted(campaign));
    machine.backend_mut().is_in_game = true;
    machine.tick_reconcile();
    assert!(machine.backend().is_mounted(campaign));
    assert!(machine.backend().is_mounted(companion));
    assert!(!machine.backend().is_mounted(skin));

    machine.backend_mut().level_name_short = "c1m1_hotel".into();
    machine.tick_reconcile();
    assert!(!machine.backend().is_mounted(campaign));
    assert!(!machine.backend().is_mounted(companion));

    machine.backend_mut().sv_pure_level = 0;
    machine.tick_reconcile();
    assert!(vpk_paths_equivalent(
        &machine.backend().mounted_vpks[0],
        skin
    ));
    assert!(!machine.backend().is_mounted(campaign));
    assert!(!machine.backend().is_mounted(companion));
}

#[test]
fn session_mode_override_restores_when_strict_purity_clears() {
    let mut backend = MockEngineBackend::new_in_game("c1m1_hotel");
    let pak = backend.mounted_vpks.pop().unwrap();
    let mode = r"G:\CustomAddons\coop_mode.vpk";
    backend.add_disk_file(mode);
    backend.mounted_vpks = vec![pak.clone()];
    let mut machine = HookStateMachine::new(backend, true);

    let _ = machine.apply_ok(
        &[],
        &[mode],
        &[mode],
        HotplugReloadHints::default(),
        scopes(&[(mode, HotplugVpkScope::Mode)]),
    );
    machine.backend_mut().sv_pure_level = 2;
    machine.tick_reconcile();
    assert_eq!(machine.backend().mounted_vpks, vec![pak.clone()]);

    machine.backend_mut().sv_pure_level = 0;
    machine.tick_reconcile();
    machine.assert_mounted(&[mode, &pak]);
}
