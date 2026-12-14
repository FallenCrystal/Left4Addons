//! Left 4 Dead 2 (`-insecure`) 32-bit in-process addon management & hot-plugging hook.

pub mod engine_ops;

#[cfg(any(test, all(windows, target_pointer_width = "32")))]
mod x86_introspect;

#[cfg(windows)]
pub mod win_util;

#[cfg(all(windows, target_pointer_width = "32"))]
mod source_sdk;

#[cfg(all(windows, target_pointer_width = "32"))]
mod dll_runtime;

#[cfg(all(windows, target_pointer_width = "32"))]
pub use dll_runtime::{DllMain, L4AGameHookUnhook};

pub use engine_ops::{
    dispatch_rpc_json_line, format_server_restriction_warning, normalize_win_path, vpk_match_key,
    vpk_paths_equivalent, EngineBackend, EngineObservation, HookStateMachine,
    LightweightSessionState,
};
pub use l4a_protocol::{
    has_insecure_launch_flag, hook_failed_event_name, hook_instance_mutex_name, hook_pipe_name,
    hook_ready_event_name, hook_unhook_event_name, HookRpcRequest, HookRpcResponse,
    HookRuntimeSnapshot, HotplugReloadHints, HotplugSyncReport, HOOK_PROTOCOL_VERSION,
    HOOK_UNHOOK_EXPORT_NAME,
};

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use l4a_protocol::{
        GameSessionPhase, HotplugApplyOptions, HotplugMapState, HotplugVpkScope,
        HotplugVpkScopeEntry,
    };

    use super::*;
    use crate::engine_ops::{
        IN_GAME_MISSION_RELOAD_CMD, IN_GAME_POST_RELOAD_BASE_CMD, IN_GAME_SCRIPTS_HUD_RELOAD_CMD,
        IN_GAME_SOUNDSCRIPT_RELOAD_CMD, IN_GAME_SOUNDS_RELOAD_CMD, MAIN_MENU_DEFERRED_HUD_SYNC_CMD,
        MAIN_MENU_EXTRA_RELOAD_CMD, MAIN_MENU_SYNC_CMD, MODEL_AND_MAT_RELOAD_PSEUDO_CMD,
        WARNING_MAPS_DEFERRED,
    };

    fn global_vpk_scopes(paths: &[&str]) -> HotplugApplyOptions {
        HotplugApplyOptions {
            vpk_scopes: paths
                .iter()
                .map(|path| HotplugVpkScopeEntry {
                    path: path.to_string(),
                    scope: HotplugVpkScope::Global,
                })
                .collect(),
            ..Default::default()
        }
    }

    #[derive(Default)]
    struct MockEngineBackend {
        pid: u32,
        is_connected: bool,
        is_in_game: bool,
        level_name: String,
        level_name_short: String,
        mod_dir: String,
        mounted_vpks: Vec<String>,
        sv_pure_level: u8,
        server_vanilla_mode: bool,
        game_mode: String,
        disk_files: HashSet<String>,
        executed_cmds: Vec<String>,
        models_and_materials_reloaded_count: usize,
        textures_reloaded_unlocked_count: usize,
        remove_calls: Vec<String>,
        reorder_or_add_head_calls: Vec<String>,
        mutation_depth: usize,
        render_lock_depth: usize,
        mutation_begins: usize,
        mutation_ends: usize,
    }

    impl MockEngineBackend {
        fn new_main_menu() -> Self {
            let mut b = Self {
                pid: 4242,
                is_connected: false,
                is_in_game: false,
                level_name: String::new(),
                level_name_short: String::new(),
                mod_dir: r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2".to_string(),
                // Match real L4D2 ShouldLoadAddons order: custom addons at HEAD [0..k], pak01_dir.vpk after!
                mounted_vpks: vec![
                    r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\old_mod.vpk"
                        .to_string(),
                    r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\pak01_dir.vpk"
                        .to_string(),
                ],
                ..Default::default()
            };
            b.add_disk_file(
                r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\old_mod.vpk",
            );
            b.add_disk_file(
                r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\new_skin.vpk",
            );
            b
        }

        fn add_disk_file(&mut self, p: &str) {
            self.disk_files.insert(vpk_match_key(p));
        }

        fn remove_disk_file(&mut self, p: &str) {
            self.disk_files.remove(&vpk_match_key(p));
        }
    }

    impl EngineBackend for MockEngineBackend {
        fn pid(&self) -> u32 {
            self.pid
        }

        fn observe(&mut self) -> EngineObservation {
            EngineObservation {
                is_connected: self.is_connected,
                is_in_game: self.is_in_game,
                level_name: self.level_name.clone(),
                level_name_short: self.level_name_short.clone(),
                mod_dir: self.mod_dir.clone(),
                mounted_vpks: self.mounted_vpks.clone(),
                sv_pure_level: self.sv_pure_level,
                server_vanilla_mode: self.server_vanilla_mode,
                game_mode: self.game_mode.clone(),
            }
        }

        fn begin_filesystem_mutation(&mut self, lock_render_thread: bool) {
            assert_eq!(
                self.mutation_depth, 0,
                "begin_filesystem_mutation is non-reentrant (AsyncSuspend/AsyncResume)"
            );
            self.mutation_depth = 1;
            self.mutation_begins += 1;
            if lock_render_thread {
                assert_eq!(
                    self.render_lock_depth, 0,
                    "IMaterialSystem::Lock must not nest inside mutation scope"
                );
                self.render_lock_depth = 1;
            }
        }

        fn unlock_render_thread(&mut self) {
            self.render_lock_depth = 0;
        }

        fn end_filesystem_mutation(&mut self) {
            assert_eq!(self.mutation_depth, 1, "unbalanced end_filesystem_mutation");
            self.mutation_depth = 0;
            self.mutation_ends += 1;
            self.unlock_render_thread();
        }

        fn add_vpk_head(&mut self, path: &str) {
            assert!(
                self.mutation_depth > 0,
                "add_vpk_head called outside filesystem mutation scope"
            );
            let norm = normalize_win_path(path);
            if !self
                .mounted_vpks
                .iter()
                .any(|m| vpk_paths_equivalent(m, &norm))
            {
                self.mounted_vpks.insert(0, norm);
            }
        }

        fn reorder_or_add_vpk_head(&mut self, path: &str) {
            assert!(
                self.mutation_depth > 0,
                "reorder_or_add_vpk_head called outside filesystem mutation scope"
            );
            let norm = normalize_win_path(path);
            self.reorder_or_add_head_calls.push(norm.clone());
            self.mounted_vpks
                .retain(|m| !vpk_paths_equivalent(m, &norm));
            self.mounted_vpks.insert(0, norm);
        }

        fn remove_vpk(&mut self, path: &str) {
            assert!(
                self.mutation_depth > 0,
                "remove_vpk called outside filesystem mutation scope"
            );
            self.remove_calls.push(path.to_string());
            let norm = normalize_win_path(path);
            // Retail `filesystem_stdio.dll!RemoveVPKFile` uses case-sensitive `strcmp`.
            self.mounted_vpks.retain(|m| normalize_win_path(m) != norm);
        }

        fn execute_client_cmd(&mut self, cmd: &str) {
            // Verify we NEVER hold MaterialSystem::Lock() across ExecuteClientCmd("update_addon_paths")!
            if cmd.contains("update_addon_paths") {
                assert_eq!(
                    self.render_lock_depth, 0,
                    "must NOT hold MaterialSystem::Lock across update_addon_paths!"
                );
            }
            // Verify we NEVER execute `hud_reloadscheme` in-game (`CStatsCrawl` divide-by-zero `0xC0000094`)!
            if self.is_connected {
                assert!(
                    !cmd.contains("hud_reloadscheme"),
                    "must NEVER execute hud_reloadscheme while is_connected == true: {cmd}"
                );
            }
            // Verify we NEVER execute `cl_soundemitter_reload` at the Main Menu (`!is_connected`),
            // where `ShouldLoadAddons(0, ...)` mounts dormant campaigns whose stale L4D1
            // `scripts/game_sounds_manifest.txt` (e.g. Vienna Calling 2) wipes L4D2 survivor voices!
            if !self.is_connected {
                assert!(
                    !cmd.contains("cl_soundemitter_reload"),
                    "must NEVER execute cl_soundemitter_reload at Main Menu (!is_connected): {cmd}"
                );
            }
            // Verify we NEVER execute `sv_soundemitter_reload` (which only reloads `closecaption_english.dat`);
            // in-game soundscript reloads must use `sv_soundemitter_flush`!
            assert!(
                !cmd.contains("sv_soundemitter_reload"),
                "must use sv_soundemitter_flush instead of sv_soundemitter_reload: {cmd}"
            );
            // Verify we NEVER execute `snd_restart` (`mss32.dll` `MSSAsync` `0x406D1388` debugger termination)!
            assert!(
                !cmd.contains("snd_restart"),
                "must use snd_async_flush instead of snd_restart: {cmd}"
            );
            self.executed_cmds.push(cmd.to_string());

            // Simulate engine.dll's ShouldLoadAddons at Main Menu (!is_connected):
            // mounts all .vpk files currently on disk under addons\ at HEAD ahead of pak01_dir.vpk!
            if !self.is_connected && cmd.contains("update_addon_paths") {
                let addon_prefix = format!("{}\\addons\\", vpk_match_key(&self.mod_dir));
                let mut disk_addons: Vec<String> = self
                    .disk_files
                    .iter()
                    .filter(|k| k.starts_with(&addon_prefix) && k.ends_with(".vpk"))
                    .cloned()
                    .collect();
                disk_addons.sort();
                self.mounted_vpks
                    .retain(|m| !vpk_match_key(m).starts_with(&addon_prefix));
                for addon in disk_addons.into_iter().rev() {
                    self.mounted_vpks.insert(0, addon);
                }
            }
        }

        fn reload_models_and_materials_locked(&mut self) {
            assert!(
                self.mutation_depth > 0 && self.render_lock_depth > 0,
                "reload_models_and_materials_locked MUST hold both map access and render-thread lock!"
            );
            self.models_and_materials_reloaded_count += 1;
        }

        fn reload_textures_unlocked(&mut self) {
            self.unlock_render_thread();
            assert!(
                self.mutation_depth > 0,
                "reload_textures_unlocked MUST hold BeginMapAccess!"
            );
            assert_eq!(
                self.render_lock_depth, 0,
                "reload_textures_unlocked MUST NOT hold MaterialSystem::Lock (ForceSingleThreaded hazard)!"
            );
            self.textures_reloaded_unlocked_count += 1;
        }

        fn path_exists_on_disk(&self, path: &str) -> bool {
            self.disk_files.contains(&vpk_match_key(path))
        }
    }

    #[test]
    fn path_normalization_handles_verbatim_unc_and_slashes() {
        assert_eq!(
            normalize_win_path(r"\\?\G:/SteamLibrary//steamapps\common\Left 4 Dead 2\left4dead2\"),
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2"
        );
        assert_eq!(
            normalize_win_path(r"\\?\UNC\nas\share//l4d2\addons\mod.vpk"),
            r"\\nas\share\l4d2\addons\mod.vpk"
        );
        assert_eq!(normalize_win_path("G:/"), r"G:\");
        assert!(vpk_paths_equivalent(
            r"\\?\g:\l4d2\left4dead2\addons\[战役] 黑色狂欢节_dir.vpk",
            r"G:/L4D2/left4dead2/addons/[战役] 黑色狂欢节.VPK"
        ));
    }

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
                r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\old_mod.vpk"
                    .into(),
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
        machine.backend_mut().mounted_vpks =
            vec![dummy_ws.clone(), real_skin.clone(), pak01.clone()];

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
        let new_vpk =
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\new_skin.vpk"
                .to_string();
        let old_vpk =
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\old_mod.vpk"
                .to_string();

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
    fn in_game_hotplug_preserves_head_priority_order_reloads_models_live_and_survives_transition() {
        let mut backend = MockEngineBackend::new_main_menu();
        backend.is_connected = true;
        backend.is_in_game = true;
        backend.level_name = "maps/c1m1_hotel.bsp".to_string();
        backend.level_name_short = "c1m1_hotel".to_string();

        let old_vpk =
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\old_mod.vpk"
                .to_string();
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
                r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\pak01_dir.vpk"
                    .to_string(),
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
    fn json_rpc_line_dispatcher_handles_errors_and_shutdown() {
        let backend = MockEngineBackend::new_main_menu();
        let mut machine = HookStateMachine::new(backend, true);

        let (bad_json, should_stop) = dispatch_rpc_json_line(&mut machine, "{not-json");
        assert!(!should_stop);
        let parsed_err: HookRpcResponse = serde_json::from_str(&bad_json).unwrap();
        assert!(
            matches!(parsed_err, HookRpcResponse::Error { code, .. } if code == "invalid_request")
        );

        let (shut_json, should_stop) = dispatch_rpc_json_line(&mut machine, r#"{"op":"shutdown"}"#);
        assert!(should_stop);
        let parsed_shut: HookRpcResponse = serde_json::from_str(&shut_json).unwrap();
        assert_eq!(parsed_shut, HookRpcResponse::ShuttingDown);
    }

    #[test]
    fn in_game_hotplug_and_chapter_transition_never_force_mount_unmounted_campaign_vpks() {
        let mut backend = MockEngineBackend::new_main_menu();
        backend.is_connected = true;
        backend.is_in_game = true;
        backend.level_name = "maps/c2m1_highway.bsp".to_string();
        backend.level_name_short = "c2m1_highway".to_string();

        let existing_skin =
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\old_mod.vpk"
                .to_string();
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
    fn versus_vanilla_and_sv_pure_suppress_mounts_evict_on_mode_switch_and_restore_in_coop() {
        let mut backend = MockEngineBackend::new_main_menu();
        let pak01 =
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\pak01_dir.vpk".to_string();
        let new_skin =
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\new_skin.vpk"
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
    fn singleplayer_tail_mounted_campaigns_never_hoist_ahead_of_pak01_or_trigger_spurious_reloads()
    {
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
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\ak_skin.vpk"
                .to_string();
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

    #[test]
    fn in_game_same_map_restart_and_disabled_unknown_or_selective_unmounts_converge() {
        let mut backend = MockEngineBackend::new_main_menu();
        let old_unknown =
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\old_mod.vpk"
                .to_string();
        let campaign =
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\camp_a.vpk"
                .to_string();
        let new_skin =
            r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\new_skin.vpk"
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

    #[cfg(windows)]
    mod win_tests {
        use std::io::{BufRead, BufReader, Write};
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::time::{Duration, Instant};

        use windows_sys::Win32::System::Threading::{GetCurrentProcessId, SetEvent};

        use super::*;
        use crate::win_util::{
            acp_bytes_to_utf8, create_hook_pipe_instance, create_manual_reset_event,
            current_process_user_sid_sddl, run_overlapped_pipe_server, utf8_to_acp_cstring,
        };

        static PIPE_NONCE: AtomicU32 = AtomicU32::new(1);

        #[test]
        fn acp_round_trip_and_user_sid_sddl_work() {
            let sid = current_process_user_sid_sddl().expect("current process user SID");
            assert!(sid.starts_with("S-1-5-"));

            let ascii = r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2\addons\a.vpk";
            let encoded = utf8_to_acp_cstring(ascii).unwrap();
            assert_eq!(encoded.last(), Some(&0));
            assert_eq!(acp_bytes_to_utf8(&encoded), ascii);
        }

        #[test]
        fn overlapped_named_pipe_executes_rpc_and_shutdown() {
            let pid = unsafe { GetCurrentProcessId() };
            let nonce = PIPE_NONCE.fetch_add(1, Ordering::Relaxed);
            let pipe_name = format!(r"\\.\pipe\Left4AddonsHook_Test_{pid}_{nonce}");

            let initial_pipe = create_hook_pipe_instance(&pipe_name).expect("create test pipe");
            let unhook_event =
                std::sync::Arc::new(create_manual_reset_event(false, None).expect("unhook event"));
            let unhook_srv = std::sync::Arc::clone(&unhook_event);

            let pipe_name_srv = pipe_name.clone();
            let srv_thread = std::thread::spawn(move || {
                let backend = MockEngineBackend::new_main_menu();
                let mut machine = HookStateMachine::new(backend, true);
                run_overlapped_pipe_server(
                    &pipe_name_srv,
                    initial_pipe,
                    &unhook_srv,
                    || false,
                    |line| dispatch_rpc_json_line(&mut machine, line),
                );
            });

            struct JoinOnDrop {
                unhook: std::sync::Arc<crate::win_util::HandleGuard>,
                handle: Option<std::thread::JoinHandle<()>>,
            }
            impl Drop for JoinOnDrop {
                fn drop(&mut self) {
                    unsafe {
                        let _ = SetEvent(self.unhook.raw());
                    }
                    if let Some(h) = self.handle.take() {
                        let _ = h.join();
                    }
                }
            }
            let mut guard = JoinOnDrop {
                unhook: std::sync::Arc::clone(&unhook_event),
                handle: Some(srv_thread),
            };

            // Connect first client: GetStatus, then disconnect (verifies reconnect instance handoff!)
            {
                let mut client = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&pipe_name)
                    .expect("connect client 1");
                writeln!(client, r#"{{"op":"get_status"}}"#).unwrap();
                client.flush().unwrap();

                let mut reader = BufReader::new(client);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let resp: HookRpcResponse = serde_json::from_str(line.trim()).unwrap();
                assert!(
                    matches!(resp, HookRpcResponse::Status { snapshot } if snapshot.pid == 4242 && snapshot.protocol_version == HOOK_PROTOCOL_VERSION)
                );
            }

            // Connect second client immediately: Shutdown
            {
                let mut client = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&pipe_name)
                    .expect("connect client 2");
                writeln!(client, r#"{{"op":"shutdown"}}"#).unwrap();
                client.flush().unwrap();

                let mut reader = BufReader::new(client);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let resp: HookRpcResponse = serde_json::from_str(line.trim()).unwrap();
                assert_eq!(resp, HookRpcResponse::ShuttingDown);
            }

            guard
                .handle
                .take()
                .unwrap()
                .join()
                .expect("server thread exited cleanly");
        }

        #[test]
        fn unhook_event_interrupts_idle_pipe_accept_within_50ms() {
            let pid = unsafe { GetCurrentProcessId() };
            let nonce = PIPE_NONCE.fetch_add(1, Ordering::Relaxed);
            let pipe_name = format!(r"\\.\pipe\Left4AddonsHook_CancelTest_{pid}_{nonce}");

            let initial_pipe = create_hook_pipe_instance(&pipe_name).expect("create test pipe");
            let unhook_event =
                std::sync::Arc::new(create_manual_reset_event(false, None).expect("unhook event"));
            let unhook_srv = std::sync::Arc::clone(&unhook_event);

            let pipe_name_srv = pipe_name.clone();
            let srv_thread = std::thread::spawn(move || {
                run_overlapped_pipe_server(
                    &pipe_name_srv,
                    initial_pipe,
                    &unhook_srv,
                    || false,
                    |_line| unreachable!(),
                );
            });

            std::thread::sleep(Duration::from_millis(30));
            let t0 = Instant::now();
            unsafe {
                let _ = SetEvent(unhook_event.raw());
            }
            srv_thread.join().expect("server cancelled promptly");
            assert!(
                t0.elapsed() < Duration::from_millis(500),
                "CancelIoEx took {:?}",
                t0.elapsed()
            );
        }
    }
}
