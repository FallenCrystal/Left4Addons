use std::collections::HashSet;

use l4a_protocol::head_mounted_vpks;

use super::{
    collect_unmanaged_addons_dir_vpks, vpk_match_key, vpk_paths_equivalent, EngineBackend,
    HookStateMachine, IN_GAME_SOUNDSCRIPT_RELOAD_CMD, MAIN_MENU_DEFERRED_HUD_SYNC_CMD,
    MAIN_MENU_SYNC_CMD,
};

fn head_order_differs(head_now: &[String], expected_head: &[String]) -> bool {
    head_now.len() < expected_head.len()
        || expected_head
            .iter()
            .enumerate()
            .any(|(idx, exp)| !vpk_paths_equivalent(&head_now[idx], exp))
}

impl<B: EngineBackend> HookStateMachine<B> {
    fn strand_pending_unmounts(&mut self, pending_unmounts: Vec<String>) {
        if !pending_unmounts.is_empty() {
            for path in pending_unmounts {
                self.add_session_unmounted(&path);
            }
            self.dirty_in_game = true;
        }
    }

    fn reconcile_in_game_vpks(
        &mut self,
        restricted: bool,
        is_in_game: bool,
        only_if_head_drifted: bool,
        force_reload: bool,
    ) {
        let obs = self.backend.observe();
        let to_unmount = self.unmounts_for_reconcile(&obs, restricted);
        let session_mounts = if restricted {
            Vec::new()
        } else {
            self.override_mounts_for_reconcile()
        };
        let head_before = head_mounted_vpks(&obs.mounted_vpks);
        let head_order = if restricted {
            Vec::new()
        } else {
            self.build_in_game_head_order(&session_mounts, &obs.mounted_vpks, &to_unmount)
        };
        let has_reordering =
            !restricted && self.session_reordered && !self.desired_enabled_addon_vpks.is_empty();
        let should_reorder_head = (!session_mounts.is_empty() || has_reordering)
            && !head_order.is_empty()
            && (!only_if_head_drifted || head_order_differs(head_before, &head_order));

        if !force_reload && to_unmount.is_empty() && !should_reorder_head {
            self.pending_transition_reload = false;
            return;
        }

        let mut scope = self.enter_mutation_scope(is_in_game);
        let unmounted = scope.unmount_paths_internal(&to_unmount, &obs.mounted_vpks, false);
        let unmounted_from_head = unmounted
            .iter()
            .any(|u| head_before.iter().any(|h| vpk_paths_equivalent(h, u)));
        if should_reorder_head {
            let _ = scope.mount_ordered_at_head(&head_order, &obs.mounted_vpks);
        }
        if force_reload || unmounted_from_head || should_reorder_head {
            if is_in_game {
                scope.reload_models_materials_and_textures();
                scope.pending_transition_reload = false;
            } else {
                scope.pending_transition_reload = true;
            }
        } else {
            scope.pending_transition_reload = false;
        }
    }

    /// Periodic ~250ms main-thread reconciliation:
    /// 1. When returning to Main Menu (`!is_connected`) after in-game hotplugging (`dirty_in_game`),
    ///    runs `update_addon_paths; mission_reload` (outside any `IMaterialSystem` lock!) so
    ///    `engine.dll`'s `g_AddonInfo` & `addonlist.txt` catch up.
    /// 2. When transitioning maps or switching server purity / `RestrictAddons` modes (`level_name_short`
    ///    or `restricts_addons` changed while `is_connected` and `dirty_in_game`), either:
    ///    - Under server restriction (`server_vanilla_mode || sv_pure_level > 0`): evicts both
    ///      disabled add-ons and Hotplug overrides without recording permanent unmounts,
    ///      strictly honoring `ShouldLoadAddons(1, ...)` / `sv_pure`; or
    ///    - Under unrestricted sessions: re-applies `RemoveVPKFile` on `session_unmounted_vpks` and
    ///      reverse-order `ReorderOrAddVPKFile(..., 0)` on `desired_enabled_addon_vpks`.
    pub fn tick_reconcile(&mut self) {
        self.sync_initial_baseline();
        let state = self.backend.observe_lightweight();
        let restricted = state.restricts_addons();
        let strict_purity = state.is_connected && state.sv_pure_level >= 2;

        if self.dirty_in_game {
            if !state.is_connected {
                // Main Menu Return Auto-Sync (m_nSignonState < 2) — do NOT hold MaterialSystem::Lock here!
                let sync_cmd = if self.dirty_hud_in_game {
                    MAIN_MENU_DEFERRED_HUD_SYNC_CMD
                } else {
                    MAIN_MENU_SYNC_CMD
                };
                self.backend.execute_client_cmd(sync_cmd);
                if self.reloaded_soundscripts_in_map {
                    self.pending_in_game_soundemitter_reload = true;
                    self.reloaded_soundscripts_in_map = false;
                }
                self.pending_main_menu_post_sync = !self.desired_enabled_addon_vpks.is_empty()
                    || !self.session_unmounted_vpks.is_empty();
                self.pending_main_menu_post_sync_model_reload = false;
                self.pending_main_menu_unmounts = std::mem::take(&mut self.session_unmounted_vpks);
                self.reset_session_tracking();
                // Retail `ExecuteClientCmd` (`VEngineClient013[103]`) runs `Cbuf_Execute` synchronously,
                // so run Main Menu cleanup immediately rather than leaving a reconnect race window.
                self.reconcile_post_main_menu_cmd();
                return;
            }

            let new_map = state.level_name_short.trim();
            let map_ready = !new_map.is_empty()
                && (state.is_in_game || (!restricted && !self.last_restricted_in_game));
            let map_changed =
                map_ready && !new_map.eq_ignore_ascii_case(self.last_level_name_short.trim());
            let restriction_changed = map_ready
                && (restricted != self.last_restricted_in_game
                    || strict_purity != self.last_strict_purity);
            let entered_gameplay = state.is_in_game && (!self.was_in_game || !self.was_connected);

            if map_changed || restriction_changed {
                self.reconcile_in_game_vpks(restricted, state.is_in_game, false, false);
                self.last_level_name_short = new_map.to_string();
                self.last_restricted_in_game = restricted;
                self.last_strict_purity = strict_purity;
            } else if self.pending_transition_reload && state.is_in_game {
                self.reconcile_in_game_vpks(restricted, true, false, true);
                self.last_restricted_in_game = restricted;
                self.last_strict_purity = strict_purity;
            } else if entered_gameplay {
                // Same-map restart or quick reconnect (`c1m1_hotel -> c1m1_hotel`) still triggers
                // `ShouldLoadAddons`, which resets `m_VPKFiles` to stale `g_AddonInfo` state.
                self.reconcile_in_game_vpks(restricted, true, true, false);
                if !new_map.is_empty() {
                    self.last_level_name_short = new_map.to_string();
                }
                self.last_restricted_in_game = restricted;
                self.last_strict_purity = strict_purity;
            }
        } else if state.is_connected {
            self.pending_main_menu_post_sync = false;
            self.pending_main_menu_post_sync_model_reload = false;
            let stranded = std::mem::take(&mut self.pending_main_menu_unmounts);
            self.strand_pending_unmounts(stranded);
            let new_map = state.level_name_short.trim();
            if !new_map.is_empty() {
                self.last_level_name_short = new_map.to_string();
            }
            self.last_restricted_in_game = restricted;
            self.last_strict_purity = strict_purity;
        } else {
            if self.pending_main_menu_post_sync {
                self.reconcile_post_main_menu_cmd();
            }
            if self.reloaded_soundscripts_in_map {
                self.pending_in_game_soundemitter_reload = true;
                self.reloaded_soundscripts_in_map = false;
            }
            self.last_level_name_short.clear();
            self.last_restricted_in_game = false;
            self.last_strict_purity = false;
        }

        if state.is_connected
            && state.is_in_game
            && !state.level_name_short.trim().is_empty()
            && self.pending_in_game_soundemitter_reload
        {
            self.backend
                .execute_client_cmd(IN_GAME_SOUNDSCRIPT_RELOAD_CMD);
            self.pending_in_game_soundemitter_reload = false;
        }

        self.was_connected = state.is_connected;
        self.was_in_game = state.is_in_game;
    }

    /// Converges `m_VPKFiles` on the frame *after* `ExecuteClientCmd("update_addon_paths; ...")`
    /// (`Cbuf_AddText` -> `CEngine::Frame` -> `Cbuf_Execute`) finishes running at the Main Menu:
    /// - Evicts any `DummyV1`/`DummyV2` placeholder `.vpk`s or disabled addons that `ShouldLoadAddons`
    ///   re-mounted from `addons\` / `addons\workshop\` (releasing their Win32 `CPackedStore` file locks);
    /// - Restores exact `desired_enabled_addon_vpks` `PATH_ADD_TO_HEAD` priority order if `ShouldLoadAddons`
    ///   altered it or unmounted custom-directory VPKs.
    fn reconcile_post_main_menu_cmd(&mut self) {
        self.pending_main_menu_post_sync = false;
        let reload_models =
            std::mem::replace(&mut self.pending_main_menu_post_sync_model_reload, false);
        let pending_unmounts = std::mem::take(&mut self.pending_main_menu_unmounts);

        let obs = self.backend.observe();
        if obs.is_connected {
            self.strand_pending_unmounts(pending_unmounts);
            return;
        }

        let head_now = head_mounted_vpks(&obs.mounted_vpks);
        let desired_keys: HashSet<String> = self
            .desired_enabled_addon_vpks
            .iter()
            .map(|p| vpk_match_key(p))
            .collect();

        let mut to_evict: Vec<String> = pending_unmounts
            .into_iter()
            .filter(|u| obs.mounted_vpks.iter().any(|m| vpk_paths_equivalent(m, u)))
            .collect();
        collect_unmanaged_addons_dir_vpks(&obs.mod_dir, head_now, &desired_keys, &mut to_evict);

        let expected_head: Vec<String> = self
            .desired_enabled_addon_vpks
            .iter()
            .filter(|p| self.backend.path_exists_on_disk(p) && self.backend.can_encode_vpk_path(p))
            .cloned()
            .collect();
        let head_order_drifted =
            !expected_head.is_empty() && head_order_differs(head_now, &expected_head);

        if to_evict.is_empty() && !head_order_drifted {
            return;
        }

        let should_reload_models = reload_models && head_order_drifted;
        let mut scope = self.enter_mutation_scope(should_reload_models);
        if !to_evict.is_empty() {
            let _ = scope.unmount_paths_internal(&to_evict, &obs.mounted_vpks, false);
        }
        if head_order_drifted {
            let _ = scope.mount_ordered_at_head(&expected_head, &obs.mounted_vpks);
            scope.record_custom_directory_mounts(&obs.mod_dir, &expected_head);
        }
        if should_reload_models {
            scope.reload_models_materials_and_textures();
        }
    }
}
