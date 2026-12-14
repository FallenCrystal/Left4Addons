mod in_game;
mod main_menu;
mod reconcile;
mod restrictions;

use std::collections::HashSet;

use l4a_protocol::{
    HookRpcRequest, HookRpcResponse, HookRuntimeSnapshot, HotplugApplyOptions, HotplugMapState,
    HotplugReloadHints, HotplugSyncReport, HotplugVpkScope, HotplugVpkScopeEntry,
};

use super::{
    dispatch_rpc_json_line, normalize_win_path, vpk_match_key, vpk_paths_equivalent, EngineBackend,
    EngineObservation, HookStateMachine,
};

pub(super) fn to_strings(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|p| (*p).to_string()).collect()
}

pub(super) fn scopes(entries: &[(&str, HotplugVpkScope)]) -> HotplugApplyOptions {
    HotplugApplyOptions {
        vpk_scopes: entries
            .iter()
            .map(|(path, scope)| HotplugVpkScopeEntry {
                path: (*path).to_string(),
                scope: scope.clone(),
            })
            .collect(),
        ..Default::default()
    }
}

pub(super) fn global_vpk_scopes(paths: &[&str]) -> HotplugApplyOptions {
    let entries: Vec<_> = paths
        .iter()
        .map(|&p| (p, HotplugVpkScope::Global))
        .collect();
    scopes(&entries)
}

pub(super) fn assert_vpks_eq(actual: &[String], expected: &[&str]) {
    assert_eq!(
        actual.len(),
        expected.len(),
        "actual={actual:?}, expected={expected:?}"
    );
    for (a, e) in actual.iter().zip(expected) {
        assert!(vpk_paths_equivalent(a, e), "mismatch: {a} != {e}");
    }
}

#[derive(Default)]
pub(crate) struct MockEngineBackend {
    pid: u32,
    pub(super) is_connected: bool,
    pub(super) is_in_game: bool,
    pub(super) level_name: String,
    pub(super) level_name_short: String,
    pub(super) mod_dir: String,
    pub(super) mounted_vpks: Vec<String>,
    pub(super) sv_pure_level: u8,
    pub(super) server_vanilla_mode: bool,
    pub(super) game_mode: String,
    disk_files: HashSet<String>,
    pub(super) executed_cmds: Vec<String>,
    pub(super) models_and_materials_reloaded_count: usize,
    pub(super) textures_reloaded_unlocked_count: usize,
    remove_calls: Vec<String>,
    reorder_or_add_head_calls: Vec<String>,
    pub(super) mutation_depth: usize,
    pub(super) render_lock_depth: usize,
    pub(super) mutation_begins: usize,
    pub(super) mutation_ends: usize,
}

pub(super) const TEST_MOD_DIR: &str = r"G:\SteamLibrary\steamapps\common\Left 4 Dead 2\left4dead2";

pub(super) fn addon_path(name: &str) -> String {
    format!(r"{TEST_MOD_DIR}\addons\{name}")
}

pub(super) fn pak01_path() -> String {
    format!(r"{TEST_MOD_DIR}\pak01_dir.vpk")
}

impl MockEngineBackend {
    pub(crate) fn new_main_menu() -> Self {
        let old_mod = addon_path("old_mod.vpk");
        let new_skin = addon_path("new_skin.vpk");
        let mut b = Self {
            pid: 4242,
            is_connected: false,
            is_in_game: false,
            level_name: String::new(),
            level_name_short: String::new(),
            mod_dir: TEST_MOD_DIR.to_string(),
            // Match real L4D2 ShouldLoadAddons order: custom addons at HEAD [0..k], pak01_dir.vpk after!
            mounted_vpks: vec![old_mod.clone(), pak01_path()],
            ..Default::default()
        };
        b.add_disk_files(&[&old_mod, &new_skin]);
        b
    }

    pub(super) fn new_in_game(level_short: &str) -> Self {
        let mut b = Self::new_main_menu();
        b.enter_game(level_short);
        b
    }

    pub(super) fn set_map(&mut self, level_short: &str) {
        self.level_name = format!("maps/{level_short}.bsp");
        self.level_name_short = level_short.to_string();
    }

    pub(super) fn set_map_vpks(&mut self, level_short: &str, vpks: &[&str]) {
        self.set_map(level_short);
        self.mounted_vpks = to_strings(vpks);
    }

    pub(super) fn enter_game(&mut self, level_short: &str) {
        self.executed_cmds.clear();
        self.is_connected = true;
        self.is_in_game = true;
        self.set_map(level_short);
    }

    pub(super) fn disconnect_to_menu(&mut self) {
        self.is_connected = false;
        self.is_in_game = false;
        self.level_name.clear();
        self.level_name_short.clear();
        self.executed_cmds.clear();
    }

    pub(super) fn is_mounted(&self, path: &str) -> bool {
        self.mounted_vpks
            .iter()
            .any(|m| vpk_paths_equivalent(m, path))
    }

    pub(super) fn add_disk_file(&mut self, p: &str) {
        self.disk_files.insert(vpk_match_key(p));
    }

    pub(super) fn add_disk_files(&mut self, paths: &[&str]) {
        for path in paths {
            self.add_disk_file(path);
        }
    }

    pub(super) fn remove_disk_file(&mut self, p: &str) {
        self.disk_files.remove(&vpk_match_key(p));
    }
}

impl HookStateMachine<MockEngineBackend> {
    pub(super) fn apply(
        &mut self,
        unmount: &[&str],
        mount: &[&str],
        desired: &[&str],
        hints: HotplugReloadHints,
        options: HotplugApplyOptions,
    ) -> HookRpcResponse {
        self.handle_request(HookRpcRequest::ApplyHotplug {
            unmount_vpks: to_strings(unmount),
            mount_vpks: to_strings(mount),
            desired_enabled_addon_vpks: to_strings(desired),
            hints,
            options,
        })
    }

    pub(super) fn apply_ok(
        &mut self,
        unmount: &[&str],
        mount: &[&str],
        desired: &[&str],
        hints: HotplugReloadHints,
        options: HotplugApplyOptions,
    ) -> (HotplugSyncReport, HookRuntimeSnapshot) {
        match self.apply(unmount, mount, desired, hints, options) {
            HookRpcResponse::HotplugApplied { report, snapshot } => (report, snapshot),
            other => panic!("unexpected response: {other:?}"),
        }
    }

    pub(super) fn unmount(
        &mut self,
        paths: &[&str],
        record_session_unmount: bool,
        expected_map: Option<HotplugMapState>,
    ) -> HookRpcResponse {
        self.handle_request(HookRpcRequest::UnmountVpks {
            paths: to_strings(paths),
            record_session_unmount,
            expected_map,
        })
    }

    pub(super) fn assert_mounted(&self, expected: &[&str]) {
        assert_vpks_eq(&self.backend().mounted_vpks, expected);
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
fn json_rpc_line_dispatcher_handles_errors_and_shutdown() {
    let backend = MockEngineBackend::new_main_menu();
    let mut machine = HookStateMachine::new(backend, true);

    let (bad_json, should_stop) = dispatch_rpc_json_line(&mut machine, "{not-json");
    assert!(!should_stop);
    let parsed_err: HookRpcResponse = serde_json::from_str(&bad_json).unwrap();
    assert!(matches!(parsed_err, HookRpcResponse::Error { code, .. } if code == "invalid_request"));

    let (shut_json, should_stop) = dispatch_rpc_json_line(&mut machine, r#"{"op":"shutdown"}"#);
    assert!(should_stop);
    let parsed_shut: HookRpcResponse = serde_json::from_str(&shut_json).unwrap();
    assert_eq!(parsed_shut, HookRpcResponse::ShuttingDown);
}
