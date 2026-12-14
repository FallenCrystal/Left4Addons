use std::collections::HashSet;

use l4a_protocol::{
    head_mounted_vpks, strip_win_dir_prefix, GameSessionPhase, HookRpcRequest, HookRpcResponse,
    HotplugApplyOptions, HotplugReloadHints, HotplugSyncReport, HotplugVpkScope,
};

use super::vpk_order::dedup_normalized_paths;
use super::{
    normalize_win_path, vpk_match_key, vpk_paths_equivalent, EngineBackend, HookStateMachine,
    IN_GAME_MISSION_RELOAD_CMD, IN_GAME_POST_RELOAD_BASE_CMD, IN_GAME_SCRIPTS_HUD_RELOAD_CMD,
    IN_GAME_SOUNDSCRIPT_RELOAD_CMD, IN_GAME_SOUNDS_RELOAD_CMD, MAIN_MENU_EXTRA_RELOAD_CMD,
    MAIN_MENU_SYNC_CMD, MODEL_AND_MAT_RELOAD_PSEUDO_CMD, WARNING_MAPS_DEFERRED,
    WARNING_NON_ACP_PATH_SKIPPED,
};

pub fn format_server_restriction_warning(
    server_vanilla_mode: bool,
    sv_pure_level: u8,
    game_mode: &str,
) -> String {
    let mode = game_mode.trim();
    match (server_vanilla_mode, sv_pure_level > 0) {
        (true, true) => {
            format!(r#"i18n:game.warnings.serverRestrictedBoth:{{"level":{sv_pure_level}}}"#)
        }
        (true, false) if !mode.is_empty() => {
            let encoded_mode = serde_json::to_string(mode).unwrap_or_else(|_| "\"\"".to_string());
            format!(r#"i18n:game.warnings.serverRestrictedModeNamed:{{"mode":{encoded_mode}}}"#)
        }
        (true, false) => "game.warnings.serverRestrictedMode".to_string(),
        (false, true) => {
            format!(r#"i18n:game.warnings.serverRestrictedPure:{{"level":{sv_pure_level}}}"#)
        }
        (false, false) => String::new(),
    }
}

impl<B: EngineBackend> HookStateMachine<B> {
    pub fn handle_request(&mut self, request: HookRpcRequest) -> HookRpcResponse {
        self.sync_initial_baseline();
        match request {
            HookRpcRequest::GetStatus => {
                let obs = self.backend.observe();
                let snapshot = self.build_snapshot(&obs);
                HookRpcResponse::Status { snapshot }
            }
            HookRpcRequest::UnmountVpks {
                paths,
                record_session_unmount,
                expected_map,
            } => {
                let obs_before = self.backend.observe();
                let phase = GameSessionPhase::from_connection(
                    obs_before.is_connected,
                    obs_before.is_in_game,
                );
                if expected_map.is_some_and(|map| {
                    !map.matches(phase, &obs_before.level_name_short, &obs_before.game_mode)
                }) {
                    return HookRpcResponse::MapChanged;
                }
                let unmounted_vpks = {
                    let mut scope = self.enter_mutation_scope(false);
                    scope.unmount_paths_internal(
                        &paths,
                        &obs_before.mounted_vpks,
                        record_session_unmount,
                    )
                };
                let obs_after = self.backend.observe();
                let snapshot = self.build_snapshot(&obs_after);
                HookRpcResponse::Unmounted {
                    unmounted_vpks,
                    snapshot,
                }
            }
            HookRpcRequest::ApplyHotplug {
                unmount_vpks,
                mount_vpks,
                desired_enabled_addon_vpks,
                hints,
                options,
            } => self.apply_hotplug(
                &unmount_vpks,
                &mount_vpks,
                &desired_enabled_addon_vpks,
                &hints,
                &options,
            ),
            HookRpcRequest::Shutdown => HookRpcResponse::ShuttingDown,
        }
    }

    fn update_desired_list(
        &mut self,
        norm_mounts: &[String],
        norm_desired: &[String],
        norm_unmounts: &[String],
    ) {
        let mut desired_keys = HashSet::new();
        self.desired_enabled_addon_vpks = norm_desired
            .iter()
            .chain(norm_mounts)
            .filter(|path| desired_keys.insert(vpk_match_key(path)))
            .cloned()
            .collect();
        self.session_unmounted_vpks
            .retain(|path| !desired_keys.contains(&vpk_match_key(path)));
        for path in norm_unmounts {
            if !desired_keys.contains(&vpk_match_key(path)) {
                self.add_session_unmounted(path);
            }
        }
    }

    fn apply_hotplug(
        &mut self,
        unmount_vpks: &[String],
        mount_vpks: &[String],
        desired_enabled_addon_vpks: &[String],
        hints: &HotplugReloadHints,
        options: &HotplugApplyOptions,
    ) -> HookRpcResponse {
        let obs_before = self.backend.observe();
        let phase =
            GameSessionPhase::from_connection(obs_before.is_connected, obs_before.is_in_game);
        if options.expected_map.as_ref().is_some_and(|map| {
            !map.matches(phase, &obs_before.level_name_short, &obs_before.game_mode)
        }) || (!unmount_vpks.is_empty()
            && obs_before.is_connected
            && (!obs_before.is_in_game || obs_before.level_name_short.trim().is_empty()))
        {
            return HookRpcResponse::MapChanged;
        }
        for entry in &options.vpk_scopes {
            self.vpk_scopes
                .insert(vpk_match_key(&entry.path), entry.scope.clone());
        }
        let norm_unmounts = dedup_normalized_paths(unmount_vpks);
        let norm_mounts = dedup_normalized_paths(mount_vpks);
        let norm_desired = dedup_normalized_paths(desired_enabled_addon_vpks);
        let needs_model_or_mat_reload =
            hints.has_models || hints.has_materials || hints.force_full_reload;

        let mut report = HotplugSyncReport {
            applied: true,
            ..Default::default()
        };

        if !obs_before.is_connected {
            // Main Menu (m_nSignonState < 2):
            // 1. Unmount requested VPKs first inside BeginMapAccess..EndMapAccess (do NOT hold
            //    MaterialSystem::Lock across ExecuteClientCmd("update_addon_paths")!).
            {
                let mut scope = self.enter_mutation_scope(false);
                report.unmounted_vpks =
                    scope.unmount_paths_internal(&norm_unmounts, &obs_before.mounted_vpks, false);
                scope.update_desired_list(&norm_mounts, &norm_desired, &norm_unmounts);
            }

            // 2. Queue native update_addon_paths; mission_reload to rebuild addonlist.txt & g_AddonInfo.
            self.backend.execute_client_cmd(MAIN_MENU_SYNC_CMD);
            report
                .executed_commands
                .push(MAIN_MENU_SYNC_CMD.to_string());

            if hints.has_scripts_or_hud || hints.force_full_reload {
                self.backend.execute_client_cmd(MAIN_MENU_EXTRA_RELOAD_CMD);
                report
                    .executed_commands
                    .push(MAIN_MENU_EXTRA_RELOAD_CMD.to_string());
            }
            if hints.has_soundscripts
                || hints.force_full_reload
                || self.reloaded_soundscripts_in_map
            {
                self.pending_in_game_soundemitter_reload = true;
                self.reloaded_soundscripts_in_map = false;
            }

            // 3. Ensure lingering unmounts stay unmounted, enforce exact reverse-order HEAD priority
            //    for desired/mounted VPKs, and run model/material reload if hinted.
            let desired_keys: HashSet<String> = self
                .desired_enabled_addon_vpks
                .iter()
                .map(|p| vpk_match_key(p))
                .collect();
            let obs_mid = self.backend.observe();
            let addons_dir_mid = if obs_mid.mod_dir.trim().is_empty() {
                String::new()
            } else {
                format!("{}\\addons", normalize_win_path(&obs_mid.mod_dir))
            };
            let mut lingering_unmounts: Vec<String> = norm_unmounts
                .iter()
                .filter(|p| !desired_keys.contains(&vpk_match_key(p)))
                .cloned()
                .collect();
            if !addons_dir_mid.is_empty() {
                for mounted in head_mounted_vpks(&obs_mid.mounted_vpks) {
                    let norm_m = normalize_win_path(mounted);
                    if strip_win_dir_prefix(&norm_m, &addons_dir_mid).is_some()
                        && !desired_keys.contains(&vpk_match_key(&norm_m))
                        && !lingering_unmounts
                            .iter()
                            .any(|e| vpk_paths_equivalent(e, &norm_m))
                    {
                        lingering_unmounts.push(norm_m);
                    }
                }
            }
            let head_order = self.build_target_head_order(&norm_mounts);

            let mut skipped_non_acp = false;
            if !lingering_unmounts.is_empty() || !head_order.is_empty() || needs_model_or_mat_reload
            {
                let mut scope = self.enter_mutation_scope(needs_model_or_mat_reload);
                if !lingering_unmounts.is_empty() {
                    let _ = scope.unmount_paths_internal(
                        &lingering_unmounts,
                        &obs_mid.mounted_vpks,
                        false,
                    );
                }
                skipped_non_acp = scope.mount_ordered_at_head(&head_order, &obs_mid.mounted_vpks);
                scope.record_custom_directory_mounts(&obs_mid.mod_dir, &head_order);
                if needs_model_or_mat_reload {
                    scope.reload_models_materials_and_textures();
                    report
                        .executed_commands
                        .push(MODEL_AND_MAT_RELOAD_PSEUDO_CMD.to_string());
                }
            }
            if skipped_non_acp {
                report
                    .warnings
                    .push(WARNING_NON_ACP_PATH_SKIPPED.to_string());
            }

            // Arm a one-shot post-sync reconciliation tick as a safeguard for deferred engine Cbuf
            // items or Dummy VPKs even when no real addons remain enabled.
            self.pending_main_menu_post_sync = true;
            self.pending_main_menu_post_sync_model_reload = false;
            self.pending_main_menu_unmounts = lingering_unmounts;

            self.dirty_in_game = false;
            self.dirty_hud_in_game = false;
            self.session_reordered = false;
            self.pending_transition_reload = false;
            self.was_connected = false;
            self.was_in_game = false;
            self.last_restricted_in_game = false;
            self.last_strict_purity = false;
            self.last_level_name_short.clear();
            self.session_unmounted_vpks.clear();
            report.deferred_to_main_menu = false;
        } else {
            // In Local Map / Server (m_nSignonState >= 2): update_addon_paths is a silent no-op!
            // Respect server `SVC_ServerInfo::m_bIsVanilla` (`RestrictAddons`) and `sv_pure` (`1`/`2`):
            // while `restricted == true`, record session mounts for future Main Menu / Coop convergence
            // and allow unmounting, but NEVER newly mount unmounted VPKs into `m_VPKFiles`!
            let restricted = obs_before.restricts_addons();
            let head_before = head_mounted_vpks(&obs_before.mounted_vpks);
            if !options.temporary_restore {
                let known_head_overrides: Vec<_> = head_before
                    .iter()
                    .filter(|path| {
                        self.vpk_scopes.get(&vpk_match_key(path)) == Some(&HotplugVpkScope::Global)
                            && norm_desired
                                .iter()
                                .any(|desired| vpk_paths_equivalent(desired, path))
                    })
                    .cloned()
                    .collect();
                self.record_custom_directory_mounts(&obs_before.mod_dir, &known_head_overrides);
                for mount in &norm_mounts {
                    if !head_before
                        .iter()
                        .any(|path| vpk_paths_equivalent(path, mount))
                    {
                        self.record_hotplug_override(mount);
                    }
                }
            }

            let effective_mounts: Vec<String> = if restricted {
                norm_mounts
                    .iter()
                    .filter(|m| {
                        head_before
                            .iter()
                            .any(|existing| vpk_paths_equivalent(existing, m))
                    })
                    .cloned()
                    .collect()
            } else {
                norm_mounts.clone()
            };
            let suppressed_mounts = restricted && effective_mounts.len() < norm_mounts.len();

            let has_vpk_mutations = !norm_unmounts.is_empty() || !effective_mounts.is_empty();
            let should_reload_subsystems =
                !restricted || has_vpk_mutations || options.pre_unmount_applied;
            let lock_for_models = needs_model_or_mat_reload && should_reload_subsystems;

            let mut skipped_non_acp = false;
            let mut reloaded_models_in_scope = false;
            let prev_desired = self.desired_enabled_addon_vpks.clone();
            if has_vpk_mutations || lock_for_models {
                let mut scope = self.enter_mutation_scope(lock_for_models);
                report.unmounted_vpks =
                    scope.unmount_paths_internal(&norm_unmounts, &obs_before.mounted_vpks, false);
                scope.update_desired_list(&norm_mounts, &norm_desired, &norm_unmounts);
                if desired_order_changed_after_unmounts(
                    &prev_desired,
                    &scope.desired_enabled_addon_vpks,
                    &norm_unmounts,
                ) {
                    scope.session_reordered = true;
                }

                if !effective_mounts.is_empty() || (!restricted && hints.force_full_reload) {
                    let head_order = scope.build_in_game_head_order(
                        &effective_mounts,
                        &obs_before.mounted_vpks,
                        &norm_unmounts,
                    );
                    skipped_non_acp =
                        scope.mount_ordered_at_head(&head_order, &obs_before.mounted_vpks);
                    if !head_order.is_empty() {
                        scope.session_reordered = true;
                    }
                }

                let did_effective_change = !restricted
                    || options.pre_unmount_applied
                    || !report.unmounted_vpks.is_empty()
                    || !effective_mounts.is_empty();
                if lock_for_models && did_effective_change {
                    scope.reload_models_materials_and_textures();
                    report
                        .executed_commands
                        .push(MODEL_AND_MAT_RELOAD_PSEUDO_CMD.to_string());
                    reloaded_models_in_scope = true;
                }
            } else {
                self.update_desired_list(&norm_mounts, &norm_desired, &norm_unmounts);
                if desired_order_changed_after_unmounts(
                    &prev_desired,
                    &self.desired_enabled_addon_vpks,
                    &norm_unmounts,
                ) {
                    self.session_reordered = true;
                }
            }

            self.dirty_in_game = true;
            if hints.has_scripts_or_hud || hints.force_full_reload {
                self.dirty_hud_in_game = true;
            }
            self.pending_transition_reload = false;
            self.was_connected = true;
            self.was_in_game = obs_before.is_in_game;
            self.last_restricted_in_game = restricted && obs_before.is_in_game;
            self.last_strict_purity = obs_before.is_in_game && obs_before.sv_pure_level >= 2;
            if !obs_before.level_name_short.trim().is_empty() {
                self.last_level_name_short = obs_before.level_name_short.trim().to_string();
            }
            report.deferred_to_main_menu = true;

            let did_effective_change = !restricted
                || options.pre_unmount_applied
                || !report.unmounted_vpks.is_empty()
                || !effective_mounts.is_empty();
            if did_effective_change {
                // Post-unlock console commands (`cl_engine_reload_rosetta` + hinted subsystems; NEVER `hud_reloadscheme` in-game!).
                if hints.has_scripts_or_hud || (!restricted && hints.force_full_reload) {
                    self.backend
                        .execute_client_cmd(IN_GAME_SCRIPTS_HUD_RELOAD_CMD);
                    report
                        .executed_commands
                        .push(IN_GAME_SCRIPTS_HUD_RELOAD_CMD.to_string());
                } else if reloaded_models_in_scope {
                    self.backend
                        .execute_client_cmd(IN_GAME_POST_RELOAD_BASE_CMD);
                    report
                        .executed_commands
                        .push(IN_GAME_POST_RELOAD_BASE_CMD.to_string());
                }

                if hints.has_missions_or_modes || (!restricted && hints.force_full_reload) {
                    self.backend.execute_client_cmd(IN_GAME_MISSION_RELOAD_CMD);
                    report
                        .executed_commands
                        .push(IN_GAME_MISSION_RELOAD_CMD.to_string());
                }
                if hints.has_soundscripts || (!restricted && hints.force_full_reload) {
                    self.backend
                        .execute_client_cmd(IN_GAME_SOUNDSCRIPT_RELOAD_CMD);
                    report
                        .executed_commands
                        .push(IN_GAME_SOUNDSCRIPT_RELOAD_CMD.to_string());
                    self.reloaded_soundscripts_in_map = true;
                    self.pending_in_game_soundemitter_reload = false;
                } else if hints.has_sounds {
                    self.backend.execute_client_cmd(IN_GAME_SOUNDS_RELOAD_CMD);
                    report
                        .executed_commands
                        .push(IN_GAME_SOUNDS_RELOAD_CMD.to_string());
                }
            }

            if skipped_non_acp {
                report
                    .warnings
                    .push(WARNING_NON_ACP_PATH_SKIPPED.to_string());
            }
            if restricted
                && (suppressed_mounts
                    || hints.force_full_reload
                    || !report.unmounted_vpks.is_empty())
            {
                let warn = format_server_restriction_warning(
                    obs_before.server_vanilla_mode,
                    obs_before.sv_pure_level,
                    &obs_before.game_mode,
                );
                if !warn.is_empty() {
                    report.warnings.push(warn);
                }
            } else if hints.has_maps {
                report.warnings.push(WARNING_MAPS_DEFERRED.to_string());
            }
        }

        let obs_after = self.backend.observe();
        if obs_after.restricts_addons() && !self.unmounts_for_reconcile(&obs_after, true).is_empty()
        {
            // Give the next reconcile tick a chance to evict residual overrides.
            self.last_restricted_in_game = false;
        }
        let active_after = if obs_after.is_connected {
            head_mounted_vpks(&obs_after.mounted_vpks)
        } else {
            obs_after.mounted_vpks.as_slice()
        };
        for path in &norm_mounts {
            if active_after.iter().any(|m| vpk_paths_equivalent(m, path)) {
                report.mounted_vpks.push(path.clone());
            }
        }

        let snapshot = self.build_snapshot(&obs_after);
        report.phase = snapshot.session_phase();

        HookRpcResponse::HotplugApplied { report, snapshot }
    }
}

fn desired_order_changed_after_unmounts(
    prev_desired: &[String],
    next_desired: &[String],
    unmounts: &[String],
) -> bool {
    if next_desired.is_empty() {
        return false;
    }
    let surviving_prev: Vec<&String> = prev_desired
        .iter()
        .filter(|path| !unmounts.iter().any(|u| vpk_paths_equivalent(path, u)))
        .collect();
    surviving_prev.len() != next_desired.len()
        || surviving_prev
            .iter()
            .zip(next_desired.iter())
            .any(|(a, b)| !vpk_paths_equivalent(a, b))
}
