mod support;

use l4a_core::game::mock::{MockGameHookBridge, MockHookCall};
use l4a_core::game::DiscoveredGameProcess;
use l4a_core::CoreError;
use l4a_protocol::{
    AddonOperationOutcome, AppConfig, CoreEvent, GameInstanceState, GameSessionPhase,
    GameUpdateDummyPolicy, HotplugVpkScope, LaunchGameRequest, ReconcileAction, ReconcileBatchItem,
    WorkshopId,
};
use l4a_vpk::{generate_dummy_vpk, AddonListFile, DummySpec};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use support::game::{setup_fake_game_layout, wait_for_hotplug, write_custom_vpk, HotplugTestEnv};
use support::write_vpk_entries;
use tempfile::tempdir;

fn assert_failed_msg(outcome: &AddonOperationOutcome, needle: &str) {
    assert!(
        matches!(outcome, AddonOperationOutcome::Failed { error } if error.message.contains(needle)),
        "expected Failed containing {needle:?}, got {outcome:?}"
    );
}

fn drop_map_on_next_apply(hook: &Arc<MockGameHookBridge>) {
    let weak = Arc::downgrade(hook);
    hook.before_next_apply(move || weak.upgrade().unwrap().set_in_game_map(true, false, ""));
}

fn timeout_err() -> l4a_core::CoreError {
    io::Error::new(io::ErrorKind::TimedOut, "mock hook stalled").into()
}

fn fake_steam(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("steam.exe");
    fs::write(&path, b"MZ_FAKE_STEAM").unwrap();
    path
}

#[cfg(windows)]
fn mklink_junction(link: &Path, target: &Path) {
    let out = std::process::Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn restricted_hotplug_evicts_a_mounted_replacement_with_a_saved_zero_flag() {
    let env = HotplugTestEnv::new();
    let stale = env.skin("stale_skin.vpk", "Stale Skin");
    env.skin("new_skin.vpk.disabled", "New Skin");
    env.write_addonlist(&[("stale_skin.vpk", false)]);

    env.insecure(5500)
        .in_game(true, "c1m1_hotel")
        .server_policy(0, true, "versus")
        .mount_all(&[&stale]);
    env.scan();
    let id = env.id_by_title("New Skin");

    let report = env.toggle_one(&id, true);
    assert_eq!(report.items[0].outcome, AddonOperationOutcome::Applied);
    assert!(env.mounted().is_empty());
    assert!(env.has_apply_call(|unmount, _, desired, _, _| {
        unmount.iter().any(|p| p.ends_with("stale_skin.vpk"))
            && desired.iter().all(|p| !p.ends_with("stale_skin.vpk"))
    }));
    assert!(stale.is_file());
    assert!(env
        .addonlist_entries()
        .contains(&("stale_skin.vpk".into(), false)));
}

#[test]
fn a_batch_conflict_leaves_the_unattempted_active_mode_mounted() {
    let env = HotplugTestEnv::new();
    let skin = env.skin("skin.vpk", "Skin");
    let campaign = env.campaign("campaign.vpk", "Campaign", "mock_chapter");
    let mode = env.mode_pack("mode.vpk");
    let pak = env.mod_dir.join("pak01_dir.vpk");

    env.insecure(5500)
        .in_game(true, "mock_chapter")
        .mount_all(&[&skin, &campaign, &mode, &pak]);
    env.scan();

    let report = env.toggle(
        &[
            env.id_by_file("skin.vpk"),
            env.id_by_file("campaign.vpk"),
            env.id_by_file("mode.vpk"),
        ],
        false,
    );
    assert_eq!(report.items[0].outcome, AddonOperationOutcome::Applied);
    assert_failed_msg(&report.items[1].outcome, "game.errors.activeMapUnload");
    assert_eq!(report.items[2].outcome, AddonOperationOutcome::NotAttempted);
    assert!(!env.has_unmount_call("mode.vpk"));
    assert!(mode.is_file());
    assert!(env.is_mounted("mode.vpk"));
}

#[test]
fn live_disable_batch_protects_a_campaign_that_becomes_active_between_items() {
    let env = HotplugTestEnv::new();
    let skin = env.skin("skin.vpk", "Skin");
    let campaign = env.campaign("campaign.vpk", "Campaign", "next_chapter");

    env.insecure(5500)
        .in_game(true, "c1m1_hotel")
        .mount_all(&[&skin]);
    env.scan();
    let ids = [env.id_by_title("Skin"), env.id_by_title("Campaign")];
    let weak_hook = Arc::downgrade(&env.hook);
    let campaign_path = campaign.to_string_lossy().into_owned();
    env.hook.after_next_unmount(move || {
        let hook = weak_hook.upgrade().unwrap();
        hook.set_in_game_map(true, true, "next_chapter");
        hook.mount_and_lock_vpks(&[campaign_path]);
    });

    let report = env.toggle(&ids, false);
    assert_eq!(report.items[0].outcome, AddonOperationOutcome::Applied);
    assert_failed_msg(&report.items[1].outcome, "game.errors.activeMapUnload");
    assert!(campaign.is_file());
    assert!(env.is_mounted("campaign.vpk"));
    assert!(!env.has_unmount_call("campaign.vpk"));
}

#[test]
fn live_disable_batch_stops_hook_requests_after_an_unmount_timeout() {
    let env = HotplugTestEnv::new();
    let paths = ["first.vpk", "second.vpk", "third.vpk"].map(|n| env.skin(n, n));

    env.insecure(5500)
        .mount_all(&paths.each_ref().map(|p| p.as_path()));
    env.scan();
    let ids = ["first.vpk", "second.vpk", "third.vpk"].map(|n| env.id_by_file(n));
    let weak_hook = Arc::downgrade(&env.hook);
    env.hook.after_next_unmount(move || {
        weak_hook
            .upgrade()
            .unwrap()
            .fail_next_unmount(timeout_err());
    });

    let report = env.toggle(&ids, false);
    assert_eq!(report.items[0].outcome, AddonOperationOutcome::Applied);
    assert_failed_msg(&report.items[1].outcome, "game.errors.hookTimeout");
    assert_eq!(report.items[2].outcome, AddonOperationOutcome::NotAttempted);
    assert!(!paths[0].is_file());
    assert!(paths[1..].iter().all(|path| path.is_file()));
    let calls = env.hook.calls();
    assert_eq!(
        calls
            .iter()
            .filter(|c| matches!(c, MockHookCall::UnmountVpks { .. }))
            .count(),
        2
    );
    assert!(!calls
        .iter()
        .any(|c| matches!(c, MockHookCall::ApplyHotplug { .. })));
}

#[tokio::test]
async fn a_profile_persists_successful_enables_after_a_later_unmount_timeout() {
    let env = HotplugTestEnv::new();
    env.skin("enable.vpk.disabled", "Enable");
    let disable = env.skin("disable.vpk", "Disable");
    env.write_addonlist(&[("enable.vpk", false), ("disable.vpk", true)]);

    env.insecure(5500).mount_all(&[&disable]);
    env.scan();
    let enabled_id = env.id_by_title("Enable");
    let profile = env.save_profile("timeout", "Timeout", vec![enabled_id]);
    env.hook.fail_next_unmount(timeout_err());

    let report = env.engine().apply_profile(&profile.id).unwrap();
    assert_eq!(
        report.batch.items[0].outcome,
        AddonOperationOutcome::Applied
    );
    assert_failed_msg(&report.batch.items[1].outcome, "game.errors.hookTimeout");
    assert!(env
        .addonlist_entries()
        .contains(&("enable.vpk".into(), true)));
    assert!(disable.is_file());
    assert!(!env.has_apply_call(|_, _, _, _, _| true));

    assert!(env.sync(true).await.applied);
    assert!(env.is_mounted("enable.vpk"));
}

#[cfg(windows)]
#[tokio::test]
async fn a_deferred_addonlist_write_preserves_newer_checkboxes_and_their_order() {
    let env = HotplugTestEnv::new();
    env.skin("new.vpk.disabled", "New Skin");
    env.skin("old.vpk", "Old Skin");
    let initial = "\"AddonList\"\n{\n\t\"new.vpk\" \"0\"\n\t\"old.vpk\" \"1\"\n}\n";
    fs::write(&env.addonlist_path, initial).unwrap();

    env.insecure(5500);
    env.scan();
    let id = env.id_by_title("New Skin");
    let game_writer = fs::OpenOptions::new()
        .write(true)
        .open(&env.addonlist_path)
        .unwrap();
    let report = env.toggle_one(&id, true);
    assert_eq!(report.items[0].outcome, AddonOperationOutcome::Applied);
    assert_eq!(fs::read_to_string(&env.addonlist_path).unwrap(), initial);

    write_custom_vpk(
        &env.workshop("unindexed.vpk"),
        "Unindexed",
        None,
        true,
        false,
        false,
    );
    env.write_addonlist(&[
        ("old.vpk", false),
        (r"workshop\unindexed.vpk", false),
        ("new.vpk", false),
    ]);
    drop(game_writer);
    env.engine().start_game_monitor();
    wait_for_hotplug(|| env.has_apply_call(|_, _, _, _, _| true)).await;
    assert_eq!(
        env.read_addonlist().entries,
        vec![
            ("old.vpk".into(), false),
            (r"workshop\unindexed.vpk".into(), false),
            ("new.vpk".into(), true),
        ]
    );
}

#[tokio::test]
async fn a_deferred_rename_waits_until_an_unrelated_active_campaign_can_be_unmounted() {
    let env = HotplugTestEnv::new().with_cfg(|c| {
        let root = Path::new(&c.loading_dir)
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let custom_addons = root.join("custom-addons");
        let workshop = custom_addons.join("workshop");
        fs::create_dir_all(&workshop).unwrap();
        c.loading_dir = custom_addons.to_string_lossy().into_owned();
        c.workshop_dir = workshop.to_string_lossy().into_owned();
    });
    let exe_str = env.exe_str();
    let custom_addons = std::path::PathBuf::from(&env.cfg.loading_dir);
    let old_path = custom_addons.join("old.vpk");
    let campaign = custom_addons.join("campaign.vpk");
    write_custom_vpk(&old_path, "Renamed Skin", None, true, false, false);
    write_custom_vpk(
        &campaign,
        "Custom Campaign",
        Some("custom_chapter"),
        false,
        false,
        false,
    );
    env.write_addonlist(&[("campaign.vpk", false)]);
    env.insecure(5500)
        .in_game(true, "c1m1_hotel")
        .mount_all(&[&old_path, &campaign]);
    env.save_cfg(|c| c.game_exe_path = Some(exe_str));
    env.scan();
    let id = env.id_by_title("Renamed Skin");
    drop_map_on_next_apply(&env.hook);

    let rename = env.rename(&id, "new.vpk");
    assert_eq!(rename.items[0].outcome, AddonOperationOutcome::Applied);
    assert!(custom_addons.join("new.vpk").is_file() && !old_path.exists());
    assert!(env.hotplug_reports().iter().any(|r| r
        .warnings
        .iter()
        .any(|w| w == "game.warnings.hotplugSyncQueued")));
    assert!(!env.has_apply_call(|_, _, _, _, _| true));

    env.in_game(true, "custom_chapter");
    let baseline = env.hook.query_count();
    env.engine().start_game_monitor();
    wait_for_hotplug(|| env.hook.query_count() >= baseline + 4).await;
    assert!(env.is_mounted("campaign.vpk"));
    assert!(!env.has_apply_call(|_, _, _, _, _| true));

    env.main_menu();
    wait_for_hotplug(|| env.is_mounted("new.vpk")).await;
}

#[tokio::test]
async fn deferred_disable_keeps_the_removed_vpks_reload_hints() {
    let env = HotplugTestEnv::new();
    let skin = env.skin_flags("skin.vpk", "Skin", true, true, true);
    env.insecure(5500)
        .in_game(true, "c1m1_hotel")
        .mount_all(&[&skin]);
    let snapshot = env.scan();
    drop_map_on_next_apply(&env.hook);

    let report = env.toggle_one(&snapshot.addons[0].id, false);
    assert_eq!(report.items[0].outcome, AddonOperationOutcome::Applied);
    assert!(!skin.exists() && env.mounted().is_empty());

    env.in_game(true, "c1m2_streets")
        .server_policy(2, false, "coop");
    env.engine().start_game_monitor();
    wait_for_hotplug(|| {
        env.hotplug_reports().iter().any(|r| {
            r.executed_commands.iter().any(|c| c.contains("r_flushlod"))
                && r.executed_commands.iter().any(|c| c == "snd_async_flush")
        })
    })
    .await;
    assert!(env.has_apply_call(|unmount, mount, _, hints, options| {
        unmount.is_empty()
            && mount.is_empty()
            && hints.has_models
            && hints.has_materials
            && hints.has_sounds
            && options.pre_unmount_applied
    }));
}

#[tokio::test]
async fn rollback_replans_the_restore_when_the_hook_rejects_the_previous_map() {
    let env = HotplugTestEnv::new();
    let skin = env.skin("skin.vpk", "Skin");
    let conflicting = env.loading("occupied.vpk");
    env.insecure(5500)
        .in_game(true, "c1m1_hotel")
        .mount_all(&[&skin]);
    let snapshot = env.scan();
    env.hook
        .after_next_unmount(move || fs::write(conflicting, b"occupied").unwrap());
    drop_map_on_next_apply(&env.hook);

    let report = env.rename(&snapshot.addons[0].id, "occupied.vpk");
    assert!(matches!(
        &report.items[0].outcome,
        AddonOperationOutcome::Failed { .. }
    ));
    assert!(skin.is_file() && env.mounted().is_empty());

    env.in_game(true, "c1m2_streets");
    env.engine().start_game_monitor();
    wait_for_hotplug(|| env.is_mounted("skin.vpk")).await;
    assert!(env.has_apply_call(|_, _, _, _, options| {
        options.temporary_restore
            && options
                .expected_map
                .as_ref()
                .is_some_and(|m| m.level_name_short == "c1m2_streets")
    }));
}

#[test]
fn workshop_update_reclassifies_a_replacement_at_a_previously_mounted_path() {
    let env = HotplugTestEnv::new().with_cfg(|c| {
        c.enable_dummy_bypass = true;
        c.game_update_dummy_policy = GameUpdateDummyPolicy::Ask;
    });
    let (loading_vpk, workshop_vpk) = env.dummy_pair(
        555111,
        "555111_skin.vpk",
        "Original Skin",
        None,
        [true, false, false],
    );
    env.scan();
    env.insecure(5500)
        .in_game(true, "c1m1_hotel")
        .mount_all(&[&loading_vpk]);
    write_custom_vpk(
        &workshop_vpk,
        "Updated Campaign",
        Some("other_campaign"),
        true,
        false,
        false,
    );
    let snapshot = env.scan();
    let issue = snapshot
        .open_issues
        .iter()
        .find(|i| {
            i.available_actions
                .contains(&ReconcileAction::AdoptWorkshopUpdate)
        })
        .unwrap();

    env.resolve(&issue.id, ReconcileAction::AdoptWorkshopUpdate);
    assert!(
        l4a_vpk::inspect_vpk_mount_scope(&loading_vpk)
            .unwrap()
            .has_missions
    );
    assert!(!env.is_mounted("555111_skin.vpk") && env.has_unmount_call("555111_skin.vpk"));
    assert!(env.has_apply_call(|_, _, _, _, options| {
        options.vpk_scopes.iter().any(|entry| {
            entry.path.ends_with("555111_skin.vpk")
                && matches!(&entry.scope, HotplugVpkScope::Selective { maps } if maps == &["other_campaign"])
        })
    }));
    assert!(env.hotplug_reports().iter().any(|r| {
        r.mounted_vpks.is_empty()
            && r.warnings
                .iter()
                .any(|w| w == "game.warnings.selectiveCampaignDeferred")
    }));
}

#[test]
fn failed_mutation_restores_the_active_mode_when_addonlist_becomes_unreadable() {
    let env = HotplugTestEnv::new();
    let mode = env.mode_pack("mode.vpk");
    env.insecure(5500)
        .in_game(true, "c1m1_hotel")
        .mount_all(&[&mode]);
    let snapshot = env.scan();

    let unreadable_path = env.addonlist_path.clone();
    let occupied_target = env.loading("target.vpk");
    env.hook.after_next_unmount(move || {
        fs::write(unreadable_path, b"\xff").unwrap();
        fs::write(occupied_target, b"occupied").unwrap();
    });

    let report = env.rename(&snapshot.addons[0].id, "target.vpk");
    assert!(matches!(
        &report.items[0].outcome,
        AddonOperationOutcome::Failed { .. }
    ));
    assert_eq!(fs::read(&env.addonlist_path).unwrap(), b"\xff");
    assert!(mode.is_file());
    assert!(env.has_apply_call(|_, mount, _, _, options| {
        options.temporary_restore && mount.iter().any(|p| p.ends_with("mode.vpk"))
    }));
    assert!(env.is_mounted("mode.vpk"));
}

#[test]
fn failed_rename_uses_a_newer_addonlist_checkbox_during_rollback() {
    let env = HotplugTestEnv::new();
    let mode = env.mode_pack("mode.vpk");
    env.write_addonlist(&[("mode.vpk", true)]);
    env.insecure(5500)
        .in_game(true, "c1m1_hotel")
        .mount_all(&[&mode]);
    let snapshot = env.scan();

    let edited = "\"AddonList\"\n{\n\t\"mode.vpk\" \"0\"\n}\n";
    let edit_path = env.addonlist_path.clone();
    let target = env.loading("occupied.vpk");
    env.hook.after_next_unmount(move || {
        fs::write(edit_path, edited).unwrap();
        fs::write(target, b"occupied").unwrap();
    });

    let report = env.rename(&snapshot.addons[0].id, "occupied.vpk");
    assert!(matches!(
        &report.items[0].outcome,
        AddonOperationOutcome::Failed { .. }
    ));
    assert!(mode.is_file());
    assert_eq!(fs::read_to_string(&env.addonlist_path).unwrap(), edited);
    assert!(!env.is_mounted("mode.vpk"));
    assert!(env.has_apply_call(|_, mount, desired, _, options| {
        options.temporary_restore && mount.is_empty() && desired.is_empty()
    }));
}

#[test]
fn partial_batch_restores_an_attempted_active_mode_when_the_disk_change_fails() {
    let env = HotplugTestEnv::new();
    let skin = env.skin("skin.vpk", "Skin");
    let mode = env.mode_pack("mode.vpk");
    env.insecure(5500)
        .in_game(true, "c1m1_hotel")
        .mount_all(&[&skin, &mode]);
    env.scan();

    let occupied = env.loading("mode.vpk.disabled");
    let hook_after_first = Arc::downgrade(&env.hook);
    env.hook.after_next_unmount(move || {
        hook_after_first
            .upgrade()
            .unwrap()
            .after_next_unmount(move || fs::write(occupied, b"occupied").unwrap());
    });
    let report = env.toggle(
        &[env.id_by_file("skin.vpk"), env.id_by_file("mode.vpk")],
        false,
    );
    assert_eq!(report.items[0].outcome, AddonOperationOutcome::Applied);
    assert!(matches!(
        &report.items[1].outcome,
        AddonOperationOutcome::Failed { .. }
    ));
    assert!(mode.is_file());
    assert!(env.is_mounted("mode.vpk"));
}

#[tokio::test]
async fn hotplug_matches_the_fallback_used_to_launch_with_a_missing_executable_override() {
    let old_root = tempdir().unwrap();
    let (old_exe, _, _) = setup_fake_game_layout(old_root.path());
    let env = HotplugTestEnv::new().with_cfg(|c| {
        c.game_exe_path = Some(old_exe.to_string_lossy().into_owned());
        c.game_launch_args = "-insecure".into();
    });
    assert_eq!(env.status().resolved_exe_path.as_deref(), old_exe.to_str());
    fs::remove_file(old_exe).unwrap();

    let launched = env
        .engine()
        .launch_game(LaunchGameRequest::default())
        .await
        .unwrap();
    assert_eq!(launched.exe_path.as_deref(), env.exe.to_str());
    let ready = env.status();
    assert_eq!(
        (
            ready.state,
            ready.hook_attached,
            ready.resolved_exe_path.as_deref()
        ),
        (GameInstanceState::HookReady, true, env.exe.to_str())
    );
    assert!(env.sync(false).await.applied);
}

#[test]
fn hotplug_matches_an_executable_override_restored_after_falling_back() {
    let override_root = tempdir().unwrap();
    let (override_exe, _, _) = setup_fake_game_layout(override_root.path());
    let env = HotplugTestEnv::new()
        .with_cfg(|c| c.game_exe_path = Some(override_exe.to_string_lossy().into_owned()));
    fs::remove_file(&override_exe).unwrap();
    assert_eq!(env.status().resolved_exe_path.as_deref(), env.exe.to_str());

    fs::write(&override_exe, b"MZ_FAKE_L4D2").unwrap();
    env.hook
        .set_process(DiscoveredGameProcess::InsecureInstance {
            pid: 5500,
            exe_path: Some(override_exe.to_string_lossy().into_owned()),
            engine_ready: true,
        });
    let status = env.status();
    assert_eq!(
        (
            status.resolved_exe_path.as_deref(),
            status.state,
            status.hook_attached
        ),
        (override_exe.to_str(), GameInstanceState::HookReady, true)
    );
}

#[test]
fn changing_the_executable_preserves_startup_locks_in_the_same_addons_directory() {
    let other = tempdir().unwrap();
    let (other_exe, _, _) = setup_fake_game_layout(other.path());
    let env = HotplugTestEnv::new();
    let skin = env.skin("startup.vpk", "Startup Skin");
    let snap = env.scan();
    let id = &snap.addons[0].id;
    env.secured(5500);
    assert_eq!(env.status().state, GameInstanceState::RunningSecured);

    env.save_cfg(|c| c.game_exe_path = Some(other_exe.to_string_lossy().into_owned()));
    let error = env
        .engine()
        .toggle_addons(std::slice::from_ref(id), false, false)
        .unwrap_err();
    assert!(
        matches!(error, CoreError::Conflict(key) if key == "game.errors.unhookedStartupVpkLocked")
    );
    assert!(skin.is_file());
}

#[tokio::test]
async fn changing_installation_keeps_the_existing_hook_detachable() {
    let other = tempdir().unwrap();
    let (other_exe, _, _) = setup_fake_game_layout(other.path());
    let env = HotplugTestEnv::new();
    env.insecure(5500);
    assert!(env.status().hook_attached);
    env.hook.set_simulate_map_load_stall(true);
    env.hook.clear_calls();

    env.save_cfg(|c| c.game_exe_path = Some(other_exe.to_string_lossy().into_owned()));
    let mismatch = env.status();
    assert_eq!(
        (
            mismatch.state,
            mismatch.last_error.as_deref(),
            mismatch.hook_attached,
            mismatch.can_attach_hook
        ),
        (
            GameInstanceState::Error,
            Some("game.errors.gameInstallMismatch"),
            true,
            false
        )
    );
    assert!(matches!(
        env.engine().sync_game_hotplug(false).await,
        Err(CoreError::Conflict(msg)) if msg == "game.errors.gameInstallMismatch"
    ));

    let detached = env.engine().detach_game_hook().await.unwrap();
    assert!(!detached.hook_attached);
    assert_eq!(
        detached.last_error.as_deref(),
        Some("game.errors.gameInstallMismatch")
    );
    assert_eq!(
        env.hook.calls(),
        vec![MockHookCall::DetachHook { pid: 5500 }]
    );
}

#[tokio::test]
async fn installation_mismatch_allows_detaching_an_incompatible_hook_without_a_cached_snapshot() {
    let other = tempdir().unwrap();
    let (other_exe, _, _) = setup_fake_game_layout(other.path());
    let env = HotplugTestEnv::new();
    let addon = env.skin("unrelated.vpk", "Unrelated");
    env.hook
        .set_process(DiscoveredGameProcess::InsecureInstance {
            pid: 5500,
            exe_path: Some(other_exe.to_string_lossy().into_owned()),
            engine_ready: true,
        });
    env.hook.set_attached_protocol_version(4);
    let snapshot = env.scan();

    let mismatch = env.status();
    assert_eq!(
        mismatch.last_error.as_deref(),
        Some("game.errors.gameInstallMismatch")
    );
    assert!(
        mismatch.hook_attached
            && mismatch.hook_protocol_version.is_none()
            && !mismatch.can_attach_hook
    );
    assert!(!env.engine().detach_game_hook().await.unwrap().hook_attached);
    assert_eq!(
        env.hook.calls(),
        vec![MockHookCall::DetachHook { pid: 5500 }]
    );
    assert_eq!(
        env.toggle_one(&snapshot.addons[0].id, false).items[0].outcome,
        AddonOperationOutcome::Applied
    );
    assert!(!addon.exists());
}

#[cfg(windows)]
#[tokio::test]
async fn hotplug_checks_the_installation_behind_an_addons_junction() {
    let other = tempdir().unwrap();
    let (other_exe, _, _) = setup_fake_game_layout(other.path());
    let env = HotplugTestEnv::new().with_cfg(|c| {
        let root = Path::new(&c.loading_dir)
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let junction = root.join("managed-addons");
        c.loading_dir = junction.to_string_lossy().into_owned();
        c.workshop_dir = junction.join("workshop").to_string_lossy().into_owned();
    });
    let target = env.mod_dir.join("addons");
    let junction = std::path::PathBuf::from(&env.cfg.loading_dir);
    env.hook
        .set_process(DiscoveredGameProcess::InsecureInstance {
            pid: 5500,
            exe_path: Some(other_exe.to_string_lossy().into_owned()),
            engine_ready: true,
        });
    assert_eq!(
        env.status().last_error.as_deref(),
        Some("game.errors.gameInstallMismatch")
    );

    mklink_junction(&junction, &target);
    let mismatch = env.status();
    assert_eq!(
        mismatch.last_error.as_deref(),
        Some("game.errors.gameInstallMismatch")
    );
    assert_eq!(
        fs::canonicalize(mismatch.resolved_exe_path.unwrap()).unwrap(),
        fs::canonicalize(&env.exe).unwrap()
    );
    assert!(matches!(
        env.engine().sync_game_hotplug(true).await,
        Err(CoreError::Conflict(key)) if key == "game.errors.gameInstallMismatch"
    ));
    assert!(env.hook.calls().is_empty());

    env.insecure(6600);
    assert_eq!(env.status().state, GameInstanceState::HookReady);
}

#[cfg(windows)]
#[tokio::test]
async fn hotplug_uses_the_native_installation_when_addons_are_junctioned_out() {
    let env = HotplugTestEnv::new().with_cfg(|c| {
        c.inherit_steam_launch_args = false;
        c.game_launch_args = "-insecure".into();
    });
    let storage = env.root.path().join("standalone-addons");
    fs::rename(&env.loading_dir, &storage).unwrap();
    mklink_junction(&env.loading_dir, &storage);

    let launched = env
        .engine()
        .launch_game(LaunchGameRequest::default())
        .await
        .unwrap();
    assert_eq!(
        fs::canonicalize(launched.exe_path.unwrap()).unwrap(),
        fs::canonicalize(&env.exe).unwrap()
    );
    assert_eq!(env.status().state, GameInstanceState::HookReady);
}

#[tokio::test]
async fn manual_sync_defers_campaign_unmount_while_a_map_is_loading() {
    let env = HotplugTestEnv::new();
    let campaign = env.campaign("campaign.vpk", "Campaign", "custom_chapter");
    let disabled = "\"AddonList\"\n{\n\t\"campaign.vpk\" \"0\"\n}\n";
    fs::write(&env.addonlist_path, disabled).unwrap();
    env.insecure(5500).mount_all(&[&campaign]);
    env.scan();

    for reported_map in ["", "c1m1_hotel"] {
        env.in_game(false, reported_map);
        assert!(matches!(
            env.engine().sync_game_hotplug(true).await,
            Err(CoreError::Conflict(key)) if key == "game.errors.mapChangedDuringHotplug"
        ));
    }
    env.in_game(true, "custom_chapter");
    assert!(matches!(
        env.engine().sync_game_hotplug(true).await,
        Err(CoreError::Conflict(key)) if key.contains("game.errors.activeMapUnload")
    ));
    assert!(env.is_mounted("campaign.vpk"));
    assert!(!env.has_apply_call(|_, _, _, _, _| true));
    assert_eq!(fs::read_to_string(&env.addonlist_path).unwrap(), disabled);

    env.in_game(true, "c1m1_hotel");
    assert!(env.sync(true).await.applied);
    assert!(!env.is_mounted("campaign.vpk"));
}

#[tokio::test]
async fn hotplug_and_manual_sync_preserve_addons_disabled_in_the_game_menu() {
    let env = HotplugTestEnv::new();
    let unchecked = env.skin("unchecked.vpk", "Unchecked");
    env.skin("first.vpk.disabled", "First");
    env.skin("second.vpk.disabled", "Second");
    env.write_addonlist(&[("unchecked.vpk", false)]);
    env.insecure(5500);
    env.scan();

    for title in ["First", "Second"] {
        let id = env.id_by_title(title);
        assert_eq!(
            env.toggle_one(&id, true).items[0].outcome,
            AddonOperationOutcome::Applied
        );
        assert!(!env.is_mounted("unchecked.vpk"));
        assert!(env
            .addonlist_entries()
            .contains(&("unchecked.vpk".into(), false)));
    }

    // An add-on left mounted by a previous sync cannot turn a saved "0" back into "1".
    env.mount_all(&[&unchecked]);
    for force in [false, true] {
        env.sync(force).await;
        assert!(!env.is_mounted("unchecked.vpk"));
        assert!(env
            .addonlist_entries()
            .contains(&("unchecked.vpk".into(), false)));
    }
}

#[tokio::test]
async fn rejects_hotplug_for_a_running_game_from_another_installation() {
    let other = tempdir().unwrap();
    let (other_exe, _, _) = setup_fake_game_layout(other.path());
    let mut env = HotplugTestEnv::new();
    env.cfg.game_exe_path = Some(env.exe_str());
    env.skin("configured.vpk", "Configured");
    env.hook
        .set_process(DiscoveredGameProcess::InsecureInstance {
            pid: 5501,
            exe_path: Some(other_exe.to_string_lossy().into_owned()),
            engine_ready: true,
        });
    env.scan();
    let original_addonlist = fs::read(&env.addonlist_path).unwrap();

    let status = env.status();
    assert_eq!(
        status.last_error.as_deref(),
        Some("game.errors.gameInstallMismatch")
    );
    assert!(!status.can_attach_hook);
    let err = env.engine().sync_game_hotplug(false).await.unwrap_err();
    assert!(matches!(err, CoreError::Conflict(msg) if msg == "game.errors.gameInstallMismatch"));
    assert!(env.hook.calls().iter().all(|c| !matches!(
        c,
        MockHookCall::EnsureAttached { .. } | MockHookCall::ApplyHotplug { .. }
    )));
    assert_eq!(fs::read(&env.addonlist_path).unwrap(), original_addonlist);

    env.insecure(5502);
    assert!(env
        .sync(false)
        .await
        .mounted_vpks
        .iter()
        .any(|p| p.ends_with("configured.vpk")));
}

#[tokio::test]
async fn manual_sync_preserves_an_addonlist_it_cannot_decode() {
    let env = HotplugTestEnv::new();
    let original = b"\"AddonList\"\n{\n\t\"corrupt\x00.vpk\" \"0\"\n\t\"unchecked.vpk\" \"0\"\n}\n";
    fs::write(&env.addonlist_path, original).unwrap();
    env.skin("unchecked.vpk", "Unchecked");
    env.insecure(5500);
    env.scan();

    let err = env.engine().sync_game_hotplug(true).await.unwrap_err();
    assert!(matches!(err, CoreError::Conflict(msg) if msg == "game.errors.addonlistSyncFailed"));
    assert_eq!(fs::read(&env.addonlist_path).unwrap(), original);
    assert!(!env.has_apply_call(|_, _, _, _, _| true));
}

#[test]
fn batch_disable_keeps_items_applied_before_the_startup_locked_addon() {
    let env = HotplugTestEnv::new();
    env.skin("startup.vpk", "Startup");
    env.skin("first.vpk.disabled", "First");
    env.skin("last.vpk.disabled", "Last");
    env.scan();
    let (first, startup, last) = (
        env.id_by_title("First"),
        env.id_by_title("Startup"),
        env.id_by_title("Last"),
    );
    env.secured(5500);
    env.status();
    env.toggle(&[first.clone(), last.clone()], true);

    let report = env.toggle(&[first, startup, last], false);
    assert_eq!(report.items[0].outcome, AddonOperationOutcome::Applied);
    assert_failed_msg(
        &report.items[1].outcome,
        "game.errors.unhookedStartupVpkLocked",
    );
    assert_eq!(report.items[2].outcome, AddonOperationOutcome::NotAttempted);
    assert!(env.loading("first.vpk.disabled").is_file());
    assert!(env.loading("startup.vpk").is_file() && env.loading("last.vpk").is_file());
}

#[test]
fn hotplug_releases_os_file_locks_on_toggle_profile_rename_and_delete() {
    let env = HotplugTestEnv::new().with_locks();
    let skin_vpk = env.skin("ak47_skin.vpk", "AK47 Skin");
    env.skin_flags("gun_sound.vpk.disabled", "Gun Sound", false, true, false);
    env.insecure(5500).mount_all(&[&skin_vpk]);
    assert_eq!(env.scan().addons.len(), 2);
    let (skin_id, sound_id) = (env.id_by_title("AK47 Skin"), env.id_by_title("Gun Sound"));

    // 1. 禁用被模拟游戏句柄锁定的 ak47_skin.vpk：若未先调用 UnmountVpks 释放锁，Windows 上将报 OS error 32
    assert!(env.toggle_one(&skin_id, false).refresh_error.is_none());
    assert!(env.loading("ak47_skin.vpk.disabled").is_file());
    assert!(env
        .hook
        .calls()
        .iter()
        .any(|c| matches!(c, MockHookCall::UnmountVpks { pid: 5500, paths } if !paths.is_empty())));
    assert!(env.has_apply_call(|unmount, _, _, _, _| unmount.len() == 1));

    // 2. 通过预设方案一键热切换启用 gun_sound.vpk（同时保持 ak47_skin 禁用）
    let profile = env.save_profile("sound-only", "Sound Only", vec![sound_id.clone()]);
    assert_eq!(
        env.engine()
            .apply_profile(&profile.id)
            .unwrap()
            .enabled_count,
        1
    );
    assert!(env.loading("gun_sound.vpk").is_file());
    // 主菜单下应同步更新 addonlist.txt
    assert_eq!(
        env.addonlist_entries(),
        vec![("gun_sound.vpk".into(), true)]
    );

    // 3. 在线重命名已挂载且锁定的 gun_sound.vpk -> custom_sound.vpk
    assert!(env
        .rename(&sound_id, "custom_sound.vpk")
        .refresh_error
        .is_none());
    assert!(env.loading("custom_sound.vpk").is_file() && env.is_mounted("custom_sound.vpk"));

    // 4. 在线删除已挂载且锁定的 custom_sound.vpk
    assert!(env.del(&sound_id, true, true).refresh_error.is_none());
    assert!(!env.loading("custom_sound.vpk").exists() && env.mounted().is_empty());

    let recorded = env.events.drain();
    assert!(recorded
        .iter()
        .any(|ev| matches!(ev, CoreEvent::AddonHotplugApplied { .. })));
    assert!(recorded
        .iter()
        .any(|ev| matches!(ev, CoreEvent::GameInstanceStatusChanged { .. })));
}

#[test]
fn in_game_hotplug_guards_active_bsp_and_triggers_targeted_subsystem_reloads() {
    let env = HotplugTestEnv::new().with_locks();
    let campaign_vpk = env.campaign_flags(
        "uz_crash.vpk",
        "Crash Course Custom",
        "uz_crash_m1",
        false,
        false,
        false,
    );
    env.skin_flags("rifle_pack.vpk.disabled", "Rifle Pack", true, true, true);
    env.insecure(6600)
        .in_game(true, "uz_crash_m1")
        .mount_all(&[&campaign_vpk]);
    let snap = env.scan();
    let campaign_id = snap
        .addons
        .iter()
        .find(|a| a.maps.iter().any(|m| m.code == "uz_crash_m1"))
        .unwrap()
        .id
        .clone();
    let rifle_id = env.id_by_title("Rifle Pack");

    // 对局内禁止禁用当前正在运行的地图包
    let err = env
        .engine()
        .toggle_addons(std::slice::from_ref(&campaign_id), false, false)
        .unwrap_err();
    assert!(matches!(err, CoreError::Conflict(msg) if msg.contains("uz_crash_m1")));
    assert!(campaign_vpk.is_file());

    // 对局内启用材质+音效+模型模组应实时头插挂载 VPK（排在 pak01_dir.vpk 之前）并执行 r_flushlod 同步重建模型缓存
    let vanilla_pak = env.pak01();
    env.mount_all(&[&vanilla_pak]);

    // 同时在 workshop/ 放置一个 Dummy v2 占位包，验证热插拔绝不会把 Dummy 占位包挂载进 m_VPKFiles
    let dummy_vpk = env.workshop("2619178067.vpk");
    generate_dummy_vpk(
        &campaign_vpk,
        &dummy_vpk,
        &DummySpec {
            workshop_id: WorkshopId::new(2619178067).unwrap(),
            original_hash: "deadbeef".into(),
            original_size: 128,
            original_time_updated: Some(1_700_000_000),
        },
    )
    .unwrap();
    env.scan();

    env.events.drain();
    env.toggle_one(&rifle_id, true);
    let status = env.status();
    assert_eq!(
        (
            status.state,
            status.phase,
            status.current_map.as_deref(),
            status.pending_main_menu_sync
        ),
        (
            GameInstanceState::HookReady,
            GameSessionPhase::InGame,
            Some("uz_crash_m1"),
            true
        )
    );

    let mounted = env.mounted();
    assert!(
        mounted[0].ends_with("rifle_pack.vpk"),
        "newly hot-plugged addon must be mounted at index 0 ahead of pak01_dir.vpk"
    );
    assert!(
        !mounted.iter().any(|p| p.contains("2619178067.vpk")),
        "Dummy v2 placeholder VPK must never be mounted into m_VPKFiles"
    );

    let hotplug_events = env.hotplug_reports();
    assert_eq!(hotplug_events.len(), 1);
    assert!(hotplug_events[0].deferred_to_main_menu);
    assert!(hotplug_events[0]
        .executed_commands
        .iter()
        .any(|c| c.contains("r_flushlod") && c.contains("mat_reloadallmaterials")));
    assert!(hotplug_events[0]
        .executed_commands
        .iter()
        .any(|c| c.contains("snd_async_flush")));

    // 再次禁用该含 .mdl 的武器模组时，同样必须触发 r_flushlod 清空旧 studiohdr_t 缓存以防 GetHardwareData 校验和崩溃
    env.events.drain();
    env.toggle_one(&rifle_id, false);
    let disable_events = env.hotplug_reports();
    assert_eq!(disable_events.len(), 1);
    assert!(disable_events[0]
        .executed_commands
        .iter()
        .any(|c| c.contains("r_flushlod")));
    assert!(!env.is_mounted("2619178067.vpk"));
}

#[tokio::test]
async fn secured_game_is_never_injected_and_launch_detach_reattach_lifecycle_works() {
    let env = HotplugTestEnv::new();
    let locked_vpk = env.skin("locked_by_vac.vpk", "Locked Mod");
    let locked_id = env.scan().addons[0].id.clone();

    // 1. 检测到未带 -insecure 的正常正版实例：严格拒绝注入，且阻止禁用在游戏启动时就已启用的 VPK
    env.secured(9001);
    let secured_status = env.status();
    assert_eq!(
        (
            secured_status.state,
            secured_status.insecure_mode,
            secured_status.hook_attached,
            secured_status.can_attach_hook
        ),
        (GameInstanceState::RunningSecured, false, false, false)
    );
    assert!(
        matches!(env.engine().attach_game_hook().await, Err(CoreError::Unsupported(msg)) if msg == "game.errors.insecureRequired")
    );
    assert!(env.hook.calls().is_empty());
    assert!(
        matches!(env.engine().toggle_addons(std::slice::from_ref(&locked_id), false, false), Err(CoreError::Conflict(msg)) if msg == "game.errors.unhookedStartupVpkLocked")
    );
    assert!(locked_vpk.is_file());

    // 2. 游戏退出后，通过 Steam 继承启动参数 (-insecure) 启动并自动挂载 Hook
    let steam = fake_steam(env.root.path());
    env.offline();
    env.hook.set_steam_exe(Some(steam));
    env.hook.set_steam_game_exe(env.exe.clone());
    env.hook
        .set_steam_launch_options(Some("-insecure -console".into()));
    let launch_status = env
        .engine()
        .launch_game(LaunchGameRequest {
            extra_args: Some("-novid".into()),
            map: Some("c2m1_highway".into()),
        })
        .await
        .unwrap();
    assert_eq!(launch_status.state, GameInstanceState::Launching);
    assert!(env.hook.calls().iter().any(|c| matches!(
        c,
        MockHookCall::LaunchViaSteam { extra_args, .. }
            if extra_args.iter().any(|a| a == "-novid") && extra_args.iter().any(|a| a == "+map") && extra_args.iter().any(|a| a == "c2m1_highway")
    )));
    let attached = env.status();
    assert_eq!(
        (
            attached.state,
            attached.hook_attached,
            attached.can_attach_hook
        ),
        (GameInstanceState::HookReady, true, false)
    );

    // 3. 手动强制同步热重载
    assert!(env.sync(true).await.applied);

    // 4. 手动安全脱钩后，同一 PID 不应被后台轮询自动重注，且暴露 can_attach_hook 供标题栏插头按钮直接挂载
    let detached = env.engine().detach_game_hook().await.unwrap();
    assert_eq!(
        (
            detached.state,
            detached.hook_attached,
            detached.can_attach_hook
        ),
        (GameInstanceState::RunningInsecureUnattached, false, true)
    );
    assert_eq!(
        env.status().state,
        GameInstanceState::RunningInsecureUnattached
    );
    let reattached = env.engine().attach_game_hook().await.unwrap();
    assert_eq!(
        (
            reattached.state,
            reattached.hook_attached,
            reattached.can_attach_hook
        ),
        (GameInstanceState::HookReady, true, false)
    );
}

#[tokio::test]
async fn in_game_hotplug_excludes_other_campaigns_bundled_assets_from_leaking_into_active_map() {
    let env = HotplugTestEnv::new().with_locks();
    // 模拟已启用的「宜昌市」战役包（含 missions/yichangshi.txt 与农夫山泉替换止痛药模型），
    // 游戏进入 c2m1_highway 时 ShouldLoadAddons 按原生规则未挂载该战役包。
    let yichang_vpk = env.campaign_flags(
        "2802325803_yichang.vpk",
        "Yichang City",
        "yichang01",
        true,
        false,
        true,
    );
    env.campaign_flags(
        "bts_campaign.vpk.disabled",
        "Back To School",
        "bts01",
        true,
        false,
        true,
    );
    env.skin_flags(
        "survivor_model.vpk.disabled",
        "Survivor Model",
        true,
        false,
        true,
    );
    let vanilla_pak = env.pak01();

    env.insecure(7788)
        .in_game(true, "c2m1_highway")
        .mount_all(&[&vanilla_pak]);
    env.scan();
    let (model_id, bts_id) = (
        env.id_by_title("Survivor Model"),
        env.id_by_title("Back To School"),
    );

    // 1. 在 c2m1_highway 内热启用普通模型包：仅挂载 survivor_model.vpk，绝不把已启用的宜昌市战役包挂入当前地图
    env.events.drain();
    env.toggle_one(&model_id, true);
    assert!(env.is_mounted("survivor_model.vpk"));
    assert!(
        !env.is_mounted("2802325803_yichang.vpk"),
        "Yichang campaign VPK must remain unmounted on c2m1_highway"
    );

    // 2. 在 c2m1_highway 内启用另一张非当前战役包（Back To School）：磁盘改为 .vpk，但跳过挂载进当前地图并给出延迟提示
    env.events.drain();
    env.toggle_one(&bts_id, true);
    assert!(env.loading("bts_campaign.vpk").is_file());
    assert!(!env.is_mounted("bts_campaign.vpk"));
    let bts_reports = env.hotplug_reports();
    assert_eq!(bts_reports.len(), 1);
    assert!(bts_reports[0].mounted_vpks.is_empty());
    assert!(bts_reports[0]
        .warnings
        .iter()
        .any(|w| w == "game.warnings.selectiveCampaignDeferred"));

    // 3. 手动热重载同步（含全量重载自动剔除误挂的非当前战役包）：
    let normal_sync = env.engine().sync_game_hotplug(false).await.unwrap();
    assert!(normal_sync.mounted_vpks.is_empty());
    assert!(!env.is_mounted("2802325803_yichang.vpk"));

    env.mount_all(&[&yichang_vpk]);
    let full_sync = env.engine().sync_game_hotplug(true).await.unwrap();
    assert!(full_sync.applied);
    assert!(
        !env.is_mounted("2802325803_yichang.vpk"),
        "force_full_reload must evict stray foreign campaign VPKs from active map"
    );
    assert!(env.is_mounted("survivor_model.vpk"));
}

#[tokio::test]
async fn in_game_hotplug_respects_server_versus_restrict_addons_and_sv_pure_policies() {
    let env = HotplugTestEnv::new().with_locks();
    let vanilla_pak = env.pak01();
    env.skin_flags("ak_skin.vpk.disabled", "AK Skin", true, false, true);
    let sound_enabled = env.skin_flags("hit_sound.vpk", "Hit Sound", false, true, false);

    // 模拟连接进入默认对抗模式服务器（`SVC_ServerInfo::m_bIsVanilla = true`, `game_mode = "versus"`）
    env.insecure(8800)
        .in_game(true, "c1m1_hotel")
        .server_policy(0, true, "versus")
        .mount_all(&[&vanilla_pak]);
    env.scan();
    let ak_id = env.id_by_title("AK Skin");

    let status_before = env.status();
    assert!(status_before.addons_restricted_by_server && status_before.server_vanilla_mode);
    assert_eq!(status_before.current_game_mode.as_deref(), Some("versus"));

    // 1. 在默认对抗模式下启用 AK 皮肤：磁盘文件正常重命名为 .vpk，但绝不挂载进游戏 m_VPKFiles，且发出清晰提示
    env.events.drain();
    env.toggle_one(&ak_id, true);
    assert!(env.loading("ak_skin.vpk").is_file());
    assert!(
        !env.is_mounted("ak_skin.vpk"),
        "default Versus server (RestrictAddons) must block hot-mounting third-party addons"
    );
    let toggle_reports = env.hotplug_reports();
    assert_eq!(toggle_reports.len(), 1);
    assert!(
        toggle_reports[0].mounted_vpks.is_empty() && toggle_reports[0].executed_commands.is_empty()
    );
    assert!(toggle_reports[0]
        .warnings
        .iter()
        .any(|w| w.contains("serverRestrictedModeNamed") && w.contains("versus")));

    // 2. 点击“游戏内强制重载同步”同样遵循服务器限制：不挂载任何第三方 VPK，且若此前误挂了音效包则立即卸载恢复纯净
    env.mount_all(&[&sound_enabled]);
    let sync_report = env.sync(true).await;
    assert!(sync_report.mounted_vpks.is_empty());
    assert!(sync_report
        .unmounted_vpks
        .iter()
        .any(|p| p.ends_with("hit_sound.vpk")));
    assert_eq!(
        env.mounted(),
        vec![vanilla_pak.to_string_lossy().into_owned()]
    );
    assert!(sync_report
        .warnings
        .iter()
        .any(|w| w.contains("serverRestrictedModeNamed")));

    // 3. 若服务器将 addonconfig 配置为允许对抗模组（`server_vanilla_mode = false`）但开启了 `sv_pure 2`，仍严格拦截第三方组件
    env.server_policy(2, false, "versus");
    let pure_sync = env.sync(true).await;
    assert!(pure_sync.mounted_vpks.is_empty());
    assert!(pure_sync
        .warnings
        .iter()
        .any(|w| w.contains("serverRestrictedPure") && w.contains("2")));

    // 4. 若服务器既未启用 RestrictAddons 且 `sv_pure 0`（如自定义社区娱乐对抗服），热重载正常挂载已启用模组
    env.server_policy(0, false, "versus");
    let unrestricted_sync = env.sync(false).await;
    assert_eq!(unrestricted_sync.mounted_vpks.len(), 2);
    assert!(env.is_mounted("ak_skin.vpk") && env.is_mounted("hit_sound.vpk"));
}

#[tokio::test]
async fn singleplayer_tail_mounted_campaigns_stay_behind_pak01_and_unlock_cleanly_without_model_reload(
) {
    let env = HotplugTestEnv::new().with_locks();
    let vanilla_pak = env.pak01();
    let yichang_vpk = env.campaign_flags(
        "2802325803_yichang.vpk",
        "Yichang City",
        "yichang01",
        true,
        false,
        true,
    );
    env.skin("ak_skin.vpk.disabled", "AK Skin");

    env.insecure(8901)
        .in_game(true, "c1m1_hotel")
        .mount_all(&[&vanilla_pak]);
    env.mount_tail(&[&yichang_vpk]);
    env.scan();

    let status0 = env.status();
    assert_eq!(status0.state, GameInstanceState::HookReady);
    assert_eq!(
        status0.mounted_vpk_count, 0,
        "tail-mounted dormant campaign behind pak01_dir.vpk must not count as active in-map mount"
    );
    let (skin_id, yichang_id) = (env.id_by_title("AK Skin"), env.id_by_title("Yichang City"));

    // 1. 单机/本地服在 c1m1_hotel 热启用皮肤：ak_skin 头插至 0，宜昌市战役保持在 pak01_dir.vpk 之后，绝不提权覆盖当前地图资产
    env.toggle_one(&skin_id, true);
    let mounted1 = env.mounted();
    assert_eq!(mounted1.len(), 3);
    assert!(
        mounted1[0].ends_with("ak_skin.vpk")
            && mounted1[1].ends_with("pak01_dir.vpk")
            && mounted1[2].ends_with("2802325803_yichang.vpk")
    );

    // 2. 强制全量对账同步同样不会驱逐或提权队尾休眠战役包
    assert!(env.sync(true).await.applied);
    let mounted2 = env.mounted();
    assert_eq!(mounted2.len(), 3);
    assert!(
        mounted2[0].ends_with("ak_skin.vpk")
            && mounted2[1].ends_with("pak01_dir.vpk")
            && mounted2[2].ends_with("2802325803_yichang.vpk")
    );

    // 3. 在对局中禁用该队尾休眠战役包：释放 OS 句柄锁完成改名，但因为未在头部生效，不触发 has_models (r_flushlod) 重载
    env.hook.clear_calls();
    env.toggle_one(&yichang_id, false);
    assert!(env.loading("2802325803_yichang.vpk.disabled").is_file());
    assert!(
        env.has_apply_call(|_, _, _, hints, _| !hints.has_models && !hints.has_materials),
        "disabling a dormant tail-mounted campaign must not trigger model/material cache flush"
    );
}

#[test]
fn hotplug_preserves_custom_addonlist_priority_instead_of_alphabetical_db_order() {
    let env = HotplugTestEnv::new();
    let z_high = env.skin("z_high_prio.vpk", "Z High Priority");
    let a_low = env.skin("a_low_prio.vpk", "A Low Priority");
    env.skin("m_new_skin.vpk.disabled", "M New Skin");
    // 用户在 addonlist.txt 中自定义将 z_high_prio 排在 a_low_prio 之前（高优先级覆盖）
    env.write_addonlist(&[("z_high_prio.vpk", true), ("a_low_prio.vpk", true)]);
    let vanilla_pak = env.pak01();

    // 按头插逆序使 m_VPKFiles 初始顺序为 [z_high_prio, a_low_prio, pak01_dir]
    env.insecure(9012)
        .mount_all(&[&a_low, &z_high, &vanilla_pak]);
    env.scan();
    let m_id = env.id_by_title("M New Skin");

    env.hook.clear_calls();
    env.toggle_one(&m_id, true);

    assert!(env.has_apply_call(|_, _, desired, _, _| {
        desired.len() == 3
            && desired[0].ends_with("z_high_prio.vpk")
            && desired[1].ends_with("a_low_prio.vpk")
            && desired[2].ends_with("m_new_skin.vpk")
    }));
    let mounted = env.mounted();
    assert!(
        mounted[0].ends_with("z_high_prio.vpk")
            && mounted[1].ends_with("a_low_prio.vpk")
            && mounted[2].ends_with("m_new_skin.vpk")
            && mounted[3].ends_with("pak01_dir.vpk")
    );
    let keys: Vec<_> = env
        .addonlist_entries()
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    assert_eq!(
        keys,
        vec!["z_high_prio.vpk", "a_low_prio.vpk", "m_new_skin.vpk"]
    );
}

#[tokio::test]
async fn auto_attach_failure_backs_off_until_manual_attach_retries() {
    let env = HotplugTestEnv::new();
    env.skin("retry_skin.vpk.disabled", "Retry Skin");
    env.insecure(9123);
    env.hook.set_attach_error(Some("模拟远程注入被拦截".into()));
    let skin_id = env.scan().addons[0].id.clone();

    assert_eq!(env.status().state, GameInstanceState::Error);
    assert_eq!(env.status().state, GameInstanceState::Error);
    env.toggle_one(&skin_id, true);

    let count_attaches = || {
        env.hook
            .calls()
            .iter()
            .filter(|c| matches!(c, MockHookCall::EnsureAttached { pid: 9123 }))
            .count()
    };
    assert_eq!(count_attaches(), 1, "auto-attach must back off after failure instead of spamming EnsureAttached on every poll/toggle");

    // 用户点击“挂载 Hook”手动重试时立即清除退避并完成连接
    env.hook.set_attach_error(None);
    assert_eq!(
        env.engine().attach_game_hook().await.unwrap().state,
        GameInstanceState::HookReady
    );
    assert_eq!(count_attaches(), 2);
}

#[tokio::test]
async fn disabling_live_hotplug_detaches_hook_while_manual_hook_still_unlocks_vpk_handles() {
    let env = HotplugTestEnv::new().with_locks();
    let skin_vpk = env.skin("locked_skin.vpk", "Locked Skin");
    env.insecure(9234).mount_all(&[&skin_vpk]);
    let skin_id = env.scan().addons[0].id.clone();
    assert_eq!(env.status().state, GameInstanceState::HookReady);

    // 1. 在设置中关闭 enable_live_hotplug 并保存：应主动卸载已挂载的 Hook
    env.save_cfg(|c| c.enable_live_hotplug = false);
    assert!(env
        .hook
        .calls()
        .iter()
        .any(|c| matches!(c, MockHookCall::DetachHook { pid: 9234 })));
    assert_eq!(
        env.status().state,
        GameInstanceState::RunningInsecureUnattached
    );

    // 2. 在 enable_live_hotplug = false 下用户手动点击“挂载 Hook”，此时禁用模组仍须通过已挂载会话预卸载释放句柄锁
    assert_eq!(
        env.engine().attach_game_hook().await.unwrap().state,
        GameInstanceState::HookReady
    );
    env.mount_all(&[&skin_vpk]);
    env.toggle_one(&skin_id, false);
    assert!(env.loading("locked_skin.vpk.disabled").is_file());

    // 3. 手动卸载后再把 enable_live_hotplug 重新打开保存：应立即恢复自动挂载
    env.engine().detach_game_hook().await.unwrap();
    assert_eq!(
        env.status().state,
        GameInstanceState::RunningInsecureUnattached
    );
    env.save_cfg(|c| c.enable_live_hotplug = true);
    assert_eq!(env.status().state, GameInstanceState::HookReady);
}

#[test]
fn auto_reconcile_workshop_adoption_unlocks_and_hot_mounts_adopted_vpk() {
    let env = HotplugTestEnv::new().with_locks().with_cfg(|c| {
        c.enable_dummy_bypass = true;
        c.auto_adopt_new_workshop_downloads = true;
    });
    let vanilla_pak = env.pak01();
    let ws_vpk = env.workshop("998877.vpk");
    write_custom_vpk(&ws_vpk, "Auto Adopted Mod", None, true, false, false);
    env.insecure(9345).mount_all(&[&ws_vpk, &vanilla_pak]);

    let snap = env.scan();
    assert!(snap.open_issues.is_empty());
    let adopted = snap
        .addons
        .iter()
        .find(|a| a.workshop_id == Some(WorkshopId(998877)))
        .expect("adopted addon present");
    let adopted_path = adopted.current_path.as_deref().expect("loading path");
    assert!(adopted_path.contains(&env.cfg.loading_dir));

    let mounted = env.mounted();
    assert!(
        mounted.iter().any(|p| p == adopted_path),
        "adopted loading/ VPK must be hot-mounted"
    );
    assert!(
        !mounted
            .iter()
            .any(|p| p.ends_with(r"workshop\998877.vpk") || p.ends_with("workshop/998877.vpk")),
        "Dummy V2 placeholder in workshop/ must not remain mounted"
    );
}

#[tokio::test]
async fn master_switch_defaults_off_launches_via_steam_blocks_startup_vpk_disable_and_relaxes_map_load_timeout(
) {
    // Default AppConfig must have Hotplug master switch disabled (`enable_hotplug == false`)
    assert!(!AppConfig::default().enable_hotplug);
    assert!(AppConfig::default().inherit_steam_launch_args);
    assert!(AppConfig::default().game_launch_args.is_empty());

    let env = HotplugTestEnv::new().with_cfg(|c| c.enable_hotplug = false);
    let startup_vpk = env.skin("startup_enabled.vpk", "Startup Enabled");
    env.skin_flags(
        "later_enabled.vpk.disabled",
        "Later Enabled",
        false,
        true,
        false,
    );
    let fake_steam_exe = fake_steam(env.root.path());
    env.hook.set_steam_exe(Some(fake_steam_exe));
    env.hook.set_steam_game_exe(env.exe.clone());
    env.hook
        .set_steam_launch_options(Some("-novid -insecure".into()));

    env.scan();
    let (startup_id, later_id) = (
        env.id_by_title("Startup Enabled"),
        env.id_by_title("Later Enabled"),
    );

    // 1. Master switch OFF: Launch Game still works via Steam (-applaunch 550) and inherits Steam launch args,
    //    without attaching Hotplug or exposing can_attach_hook.
    assert_eq!(
        env.engine()
            .launch_game(LaunchGameRequest::default())
            .await
            .unwrap()
            .state,
        GameInstanceState::Launching
    );
    assert!(env.hook.calls().iter().any(
        |c| matches!(c, MockHookCall::LaunchViaSteam { extra_args, .. } if extra_args.is_empty())
    ));

    let unhooked = env.status();
    assert_eq!(
        (
            unhooked.state,
            unhooked.hook_attached,
            unhooked.can_attach_hook
        ),
        (GameInstanceState::RunningInsecureUnattached, false, false)
    );
    assert!(
        matches!(env.engine().attach_game_hook().await, Err(CoreError::Unsupported(msg)) if msg == "game.errors.hotplugDisabled")
    );

    // 2. Unhooked game blocks disabling startup-enabled VPK, allows enabling a disabled VPK,
    //    and allows disabling that newly enabled VPK again before restarting.
    assert!(matches!(
        env.engine().toggle_addons(std::slice::from_ref(&startup_id), false, false),
        Err(CoreError::Conflict(msg)) if msg == "game.errors.unhookedStartupVpkLocked"
    ));
    assert!(startup_vpk.is_file());

    env.toggle_one(&later_id, true);
    assert!(env.loading("later_enabled.vpk").is_file());
    env.toggle_one(&later_id, false);
    assert!(env.loading("later_enabled.vpk.disabled").is_file());

    // 3. Turning master switch ON attaches Hook; simulating a map-loading stall preserves HookReady (LoadingMap).
    env.save_cfg(|c| c.enable_hotplug = true);
    let hooked = env.status();
    assert_eq!(
        (hooked.state, hooked.hook_attached),
        (GameInstanceState::HookReady, true)
    );

    env.hook.set_simulate_map_load_stall(true);
    let stalled = env.status();
    assert_eq!(
        stalled.state,
        GameInstanceState::HookReady,
        "hooked instance must tolerate map-loading main-thread stalls without dropping into Error"
    );
    assert_eq!(stalled.phase, GameSessionPhase::LoadingMap);

    env.hook.set_simulate_map_load_stall(false);
    env.in_game(true, "c1m1_hotel");
    let recovered = env.status();
    assert_eq!(
        (
            recovered.state,
            recovered.phase,
            recovered.current_map.as_deref()
        ),
        (
            GameInstanceState::HookReady,
            GameSessionPhase::InGame,
            Some("c1m1_hotel")
        )
    );
}

#[tokio::test]
async fn unhooked_game_allows_reconcile_ignore_and_toggle_with_dummy_while_blocking_startup_dummy_deletion(
) {
    let env = HotplugTestEnv::new().with_cfg(|c| {
        c.enable_hotplug = false;
        c.enable_dummy_bypass = true;
        c.game_update_dummy_policy = GameUpdateDummyPolicy::Ask;
    });
    // 1. Enabled loading/ addon with a startup-enabled Dummy V2 in workshop/
    let (_, ws1) = env.dummy_pair(
        555111,
        "555111_enabled.vpk",
        "Enabled With Dummy",
        None,
        [true, false, false],
    );
    // 2. Disabled loading/ addon that ALSO has a startup-enabled Dummy V2 in workshop/
    let (_, ws2) = env.dummy_pair(
        555222,
        "555222_disabled.vpk.disabled",
        "Disabled With Dummy",
        None,
        [false, true, false],
    );
    env.scan();
    let disabled_id = env.id_by_wid(555222);

    // Start unhooked game so both `555111_enabled.vpk`, `workshop/555111.vpk`, and `workshop/555222.vpk` are locked
    env.secured(9333);
    assert_eq!(env.status().state, GameInstanceState::RunningSecured);

    // Enabling and re-disabling `555222` in loading/ must succeed because it only renames `loading/555222_disabled.vpk*`,
    // never mutating `workshop/555222.vpk`!
    env.toggle_one(&disabled_id, true);
    assert!(env.loading("555222_disabled.vpk").is_file());
    env.toggle_one(&disabled_id, false);
    assert!(env.loading("555222_disabled.vpk.disabled").is_file());

    // Deleting `555222` from disk must be blocked while unhooked because `workshop/555222.vpk` was enabled at startup!
    assert!(matches!(
        env.engine().delete_addons(std::slice::from_ref(&disabled_id), true, false),
        Err(CoreError::Conflict(msg)) if msg == "game.errors.unhookedStartupVpkLocked"
    ));
    assert!(ws2.is_file());

    // Overwrite `workshop/555111.vpk` with a real VPK to trigger a DummyOverwritten reconcile issue
    write_custom_vpk(&ws1, "Enabled With Dummy v2", None, true, true, false);
    let snap_with_issue = env.scan();
    assert_eq!(snap_with_issue.open_issues.len(), 1);
    let issue_id = snap_with_issue.open_issues[0].id.clone();

    // Mutating reconcile action (`AdoptWorkshopUpdate`) must be blocked while unhooked
    assert!(matches!(
        env.engine().resolve_issue(&issue_id, ReconcileAction::AdoptWorkshopUpdate),
        Err(CoreError::Conflict(msg)) if msg == "game.errors.unhookedStartupVpkLocked"
    ));

    // DB-only `Ignore` action must succeed while unhooked!
    assert!(env
        .resolve(&issue_id, ReconcileAction::Ignore)
        .open_issues
        .is_empty());
}

#[test]
fn in_game_hotplug_syncs_addonlist_with_single_backslash_and_preserves_unpacked_dirs() {
    let env = HotplugTestEnv::new().with_cfg(|c| c.enable_dummy_bypass = false);
    let ws_vpk = env.workshop("3732190680.vpk");
    write_custom_vpk(&ws_vpk, "Workshop Rifle", None, true, false, false);
    env.skin("hot_skin.vpk.disabled", "Hot Skin");
    // Retain the user's "0" flag even when a previous sync left the workshop VPK mounted.
    env.write_addonlist(&[
        ("workshop\\3732190680.vpk", false),
        ("my_unpacked_addon", false),
        ("hot_skin.vpk", false),
    ]);
    let vanilla_pak = env.pak01();

    env.insecure(9444)
        .in_game(true, "c1m1_hotel")
        .mount_all(&[&ws_vpk, &vanilla_pak]);
    env.scan();
    let hot_skin_id = env.id_by_title("Hot Skin");

    // Toggle addon ON while actively in-game (`is_connected = true`)
    env.toggle_one(&hot_skin_id, true);

    // `addonlist.txt` must already be updated on disk during the active match using single-backslash format
    let raw = fs::read_to_string(&env.addonlist_path).unwrap();
    assert!(
        raw.contains("\"workshop\\3732190680.vpk\""),
        "addonlist.txt must write single backslash for workshop entries: {raw}"
    );
    assert!(
        !raw.contains("workshop\\\\3732190680.vpk"),
        "addonlist.txt must not double-escape backslashes: {raw}"
    );
    let map: HashMap<_, _> = AddonListFile::parse(&raw).entries.into_iter().collect();
    assert_eq!(map.get("workshop\\3732190680.vpk"), Some(&false));
    assert_eq!(map.get("hot_skin.vpk"), Some(&true));
    assert_eq!(
        map.get("my_unpacked_addon"),
        Some(&false),
        "disabled unpacked addon directory must retain its \"0\" state"
    );
}

#[test]
fn game_monitor_with_explicit_handle_emits_live_status_changes_from_non_tokio_setup_thread() {
    let env = HotplugTestEnv::new();
    let exe_str = env.exe_str();
    let engine = env.engine().clone();

    // Replicate Tauri `.setup(|app| ...)` running on a plain OS thread without `rt.enter()`.
    assert!(
        tokio::runtime::Handle::try_current().is_err(),
        "test must run outside an entered Tokio runtime context"
    );
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    engine.start_game_monitor_with_handle(rt.handle());

    let wait_for_status = |predicate: &dyn Fn(&l4a_protocol::GameInstanceStatus) -> bool| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            for ev in env.events.drain() {
                if let CoreEvent::GameInstanceStatusChanged { status } = ev {
                    if predicate(&status) {
                        return status;
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("timed out waiting for expected GameInstanceStatusChanged event from monitor");
    };

    env.hook
        .set_process(DiscoveredGameProcess::InsecureInstance {
            pid: 7777,
            exe_path: Some(exe_str.clone()),
            engine_ready: false,
        });
    assert_eq!(
        wait_for_status(&|s| s.state == GameInstanceState::WaitingForEngine).pid,
        Some(7777)
    );

    env.insecure(7777);
    assert!(
        wait_for_status(&|s| {
            s.state == GameInstanceState::HookReady && s.phase == GameSessionPhase::MainMenu
        })
        .hook_attached
    );

    env.in_game(true, "c2m1_highway");
    let in_game = wait_for_status(&|s| {
        s.state == GameInstanceState::HookReady
            && s.phase == GameSessionPhase::InGame
            && s.current_map.as_deref() == Some("c2m1_highway")
    });
    assert_eq!(in_game.current_map.as_deref(), Some("c2m1_highway"));

    env.offline();
    assert!(!wait_for_status(&|s| s.state == GameInstanceState::Stopped).hook_attached);

    rt.block_on(engine.shutdown());
}

#[test]
fn disabling_addon_with_cjk_vpk_and_missing_or_disabled_addonlist_never_panics_or_flips_zero_flags()
{
    let env = HotplugTestEnv::new().with_cfg(|c| c.enable_hotplug = false);
    // 1. `addonlist.txt` does NOT exist yet, and `addons/` contains `求生之路.vpk` + `target_mod.vpk`:
    //    disabling `target_mod.vpk` with hotplug OFF must never panic on UTF-8 char boundaries!
    let cjk_vpk = env.skin("求生之路.vpk", "Left 4 Dead CN");
    env.skin("target_mod.vpk", "Target Mod");
    env.skin("player_unchecked.vpk", "Player Unchecked In Game");
    fs::remove_file(&env.addonlist_path).unwrap();
    assert!(!env.addonlist_path.exists());

    env.scan();
    let (target_id, cjk_id) = (
        env.id_by_title("Target Mod"),
        env.id_by_title("Left 4 Dead CN"),
    );

    env.toggle_one(&target_id, false);
    assert!(env.loading("target_mod.vpk.disabled").is_file());
    assert!(
        !env.addonlist_path.exists(),
        "disabling an addon with hotplug OFF must not create or rewrite addonlist.txt"
    );

    // 2. Seed `addonlist.txt` where the player unchecked `player_unchecked.vpk` (`"0"`) inside L4D2.
    //    Disabling/enabling `target_mod.vpk` with hotplug OFF must NOT touch `addonlist.txt`.
    let initial_addonlist =
        "\"AddonList\"\n{\n\t\"求生之路.vpk\"\t\t\"1\"\n\t\"player_unchecked.vpk\"\t\t\"0\"\n}\n";
    fs::write(&env.addonlist_path, initial_addonlist).unwrap();
    env.toggle_one(&target_id, true);
    env.toggle_one(&target_id, false);
    assert_eq!(
        fs::read_to_string(&env.addonlist_path).unwrap(),
        initial_addonlist,
        "addonlist.txt must remain completely untouched when enable_hotplug is false"
    );

    // 3. Turn hotplug ON with an attached `-insecure` game where `player_unchecked.vpk` is NOT mounted:
    //    disabling `求生之路.vpk` removes `求生之路.vpk` while preserving `"player_unchecked.vpk" "0"`!
    env.save_cfg(|c| c.enable_hotplug = true);
    let vanilla_pak = env.pak01();
    env.insecure(9666).mount_all(&[&cjk_vpk, &vanilla_pak]);

    env.toggle_one(&cjk_id, false);
    let parsed = AddonListFile::parse(&fs::read_to_string(&env.addonlist_path).unwrap());
    assert_eq!(
        parsed.entries,
        vec![("player_unchecked.vpk".to_string(), false)],
        "hotplug addonlist sync must preserve \"0\" on untouched VPKs disabled by the player in-game"
    );
}

#[tokio::test]
async fn hotplug_rolls_back_failed_batches_defers_campaigns_during_map_load_and_guards_companion_vpks(
) {
    let env = HotplugTestEnv::new().with_locks();
    let vanilla_pak = env.pak01();

    // 1. Multi-part custom campaign (`lb_m1`) + companion asset pack sharing identical `addoninfo.txt` CRC,
    //    plus a Mutation mode pack that lists official `c1m1_hotel` in `missions/*.txt` without any `.bsp`,
    //    plus two normal skins for conflict-rollback testing, plus a disabled foreign campaign (`yichang01`).
    let shared_addoninfo =
        b"\"AddonInfo\"\n{\n  \"addontitle\" \"Last Breath\"\n  \"addonauthor\" \"jaiz\"\n}\n";
    let lb_main = env.loading("lb_part1.vpk");
    write_vpk_entries(
        &lb_main,
        &[
            ("addoninfo.txt", shared_addoninfo),
            ("missions/lb.txt", b"\"mission\"\n{\n  \"Name\" \"LastBreath\"\n  \"modes\" { \"coop\" { \"1\" { \"Map\" \"lb_m1\" } } }\n}\n"),
        ],
    );
    let lb_companion = env.loading("lb_assets.vpk");
    write_vpk_entries(
        &lb_companion,
        &[
            ("addoninfo.txt", shared_addoninfo),
            ("models/props/lb_tree.mdl", b"IDST0_TREE"),
        ],
    );
    let mutation_on_official = env.loading("mutation_official.vpk");
    write_vpk_entries(
        &mutation_on_official,
        &[
            ("addoninfo.txt", b"\"AddonInfo\"\n{\n  \"addontitle\" \"Official Map Mutation\"\n}\n"),
            ("modes/mymut.txt", b"\"mymut\"\n{\n  \"base\" \"coop\"\n}\n"),
            ("missions/campaign1_mut.txt", b"\"mission\"\n{\n  \"Name\" \"L4D2C1\"\n  \"modes\" { \"mymut\" { \"1\" { \"Map\" \"c1m1_hotel\" } } }\n}\n"),
        ],
    );

    let skin_a = env.skin_flags("skin_a.vpk", "Skin A", true, false, true);
    let skin_b = env.skin_flags("skin_b.vpk", "Skin B", true, false, true);
    env.campaign_flags(
        "foreign_yichang.vpk.disabled",
        "Foreign Yichang",
        "yichang01",
        true,
        false,
        true,
    );

    env.insecure(9777);
    env.scan();
    let (skin_a_id, mut_id, foreign_id, lb_companion_id) = (
        env.id_by_title("Skin A"),
        env.id_by_title("Official Map Mutation"),
        env.id_by_title("Foreign Yichang"),
        env.id_by_file("lb_assets.vpk"),
    );

    // A) Failed rename conflict (`skin_a.vpk` -> `skin_b.vpk` already occupied) MUST roll back
    //    without emitting `AddonHotplugApplied` or flushing models!
    env.in_game(true, "c1m1_hotel").mount_all(&[
        &skin_a,
        &skin_b,
        &mutation_on_official,
        &vanilla_pak,
    ]);
    env.events.drain();
    env.hook.clear_calls();
    assert!(env
        .rename(&skin_a_id, "skin_b.vpk")
        .items
        .iter()
        .all(|i| i.outcome != AddonOperationOutcome::Applied));
    assert!(
        env.hotplug_reports().is_empty(),
        "failed batch must roll back instead of emitting AddonHotplugApplied"
    );
    assert!(
        env.is_mounted("skin_a.vpk"),
        "pre-unmounted skin_a.vpk must be restored after failed rename batch"
    );

    // B) Disabling a Mutation pack that lists official `c1m1_hotel` while playing `c1m1_hotel` MUST succeed!
    env.toggle_one(&mut_id, false);
    assert!(env.loading("mutation_official.vpk.disabled").is_file());

    // C) During LoadingMap (`is_connected = true`, `level_name_short = ""`), enabling a foreign campaign
    //    MUST defer mounting instead of hoisting it ahead of `pak01_dir.vpk`!
    env.in_game(false, "");
    env.toggle_one(&foreign_id, true);
    assert!(!env.is_mounted("foreign_yichang.vpk"), "foreign campaign must not be force-mounted at HEAD while map name is empty during LoadingMap");

    // D) While playing custom map `lb_m1`, disabling the companion asset VPK (`lb_assets.vpk`) MUST be blocked,
    //    and manual `sync_game_hotplug` must also refuse to unmount an externally disabled active campaign VPK!
    env.in_game(true, "lb_m1")
        .mount_all(&[&lb_main, &lb_companion, &vanilla_pak]);
    let companion_err = env
        .engine()
        .toggle_addons(std::slice::from_ref(&lb_companion_id), false, false)
        .unwrap_err();
    assert!(
        matches!(companion_err, CoreError::Conflict(ref msg) if msg.contains("lb_m1")),
        "companion VPK of active custom map must be protected: {companion_err:?}"
    );
}

#[test]
fn resolve_issues_batch_unlocks_per_item_and_auto_resolve_keeps_partial_commits() {
    let env = HotplugTestEnv::new().with_locks().with_cfg(|c| {
        c.enable_dummy_bypass = true;
        c.game_update_dummy_policy = GameUpdateDummyPolicy::AutoAdoptKeepCustomizations;
    });
    let vanilla_pak = env.pak01();

    // Two managed addons with Dummies: #1 is a free skin (`1001`), #2 is an active campaign (`2002`).
    let (skin_loading, skin_ws) = env.dummy_pair(
        1001,
        "[1001] skin_free.vpk",
        "Free Skin",
        None,
        [true, false, false],
    );
    let (camp_loading, camp_ws) = env.dummy_pair(
        2002,
        "[2002] active_camp.vpk",
        "Active Campaign",
        Some("ac_m1"),
        [false, false, false],
    );
    env.insecure(8181).in_game(true, "ac_m1").mount_all(&[
        &skin_loading,
        &camp_loading,
        &vanilla_pak,
    ]);

    // Clear active auto-policy first so batch test can exercise explicit `resolve_issues_batch`.
    env.save_cfg(|c| c.game_update_dummy_policy = GameUpdateDummyPolicy::Ask);
    env.scan();

    // Simulate Steam overwriting BOTH Dummies while game is running.
    write_custom_vpk(&skin_ws, "Free Skin Updated", None, true, false, false);
    write_custom_vpk(
        &camp_ws,
        "Active Campaign Updated",
        Some("ac_m1"),
        false,
        false,
        false,
    );
    let snap = env.scan();
    let issue_for = |wid: u64| {
        snap.open_issues
            .iter()
            .find(|i| i.workshop_id == Some(WorkshopId(wid)))
            .unwrap()
            .id
            .clone()
    };
    let (free_issue, camp_issue) = (issue_for(1001), issue_for(2002));

    // Batch resolve deletes `skin_loading` via `KeepWorkshopDeleteLoading` (unmounting it first),
    // then hits active-map guard on `camp_loading` while keeping issue #1 committed!
    let batch = env
        .engine()
        .resolve_issues_batch(&[
            ReconcileBatchItem {
                issue_id: free_issue,
                action: ReconcileAction::KeepWorkshopDeleteLoading,
            },
            ReconcileBatchItem {
                issue_id: camp_issue.clone(),
                action: ReconcileAction::KeepWorkshopDeleteLoading,
            },
        ])
        .unwrap();
    assert!(
        batch.items[0].ok,
        "item 0 failed: {:?}; item 1: {:?}",
        batch.items[0].error, batch.items[1].error
    );
    assert!(!batch.items[1].ok && batch.items[1].error.is_some());
    assert!(!skin_loading.exists());
    assert!(
        camp_loading.exists(),
        "active campaign must remain untouched when blocked per-item"
    );

    // Re-create a Dummy-overwritten pair for #3 (`3003`) alongside #2 (`2002`), enable auto-policy,
    // and confirm `scan()` keeps #3's partial auto-resolve commit when #2 fails mid-auto-resolve!
    let (_, free2_ws) = env.dummy_pair(
        3003,
        "[3003] skin_free2.vpk",
        "Free Skin 2",
        None,
        [true, false, false],
    );
    env.scan();
    write_custom_vpk(&free2_ws, "Free Skin 2 Updated", None, true, false, false);

    env.save_cfg(|c| {
        c.game_update_dummy_policy = GameUpdateDummyPolicy::AutoAdoptKeepCustomizations
    });
    let after_auto = env.scan();
    assert!(
        !after_auto
            .open_issues
            .iter()
            .any(|i| i.workshop_id == Some(WorkshopId(3003))),
        "partial auto-resolve commit #3003 must persist even when #2002 fails"
    );
    assert!(
        after_auto.open_issues.iter().any(|i| i.id == camp_issue),
        "blocked #2002 issue must remain open after partial auto-resolve"
    );
}

#[test]
fn hotplug_includes_main_menu_head_scopes_and_expansion() {
    let env = HotplugTestEnv::new();
    let vanilla_pak = env.pak01();
    let menu_camp = env.campaign_flags(
        "menu_camp.vpk",
        "Menu Campaign",
        "mc_m1",
        false,
        false,
        false,
    );
    let native_skin = env.skin("native_skin.vpk", "Native Skin");
    env.skin("toggle_skin.vpk.disabled", "Toggle Skin");

    env.insecure(8282)
        .main_menu()
        .mount_all(&[&menu_camp, &native_skin, &vanilla_pak]);
    env.scan();
    let toggle_id = env.id_by_title("Toggle Skin");

    env.hook.clear_calls();
    env.toggle_one(&toggle_id, true);

    assert!(env.has_apply_call(|_, _, _, _, options| {
        let has_camp = options.vpk_scopes.iter().any(|s| {
            s.path.ends_with("menu_camp.vpk")
                && matches!(s.scope, HotplugVpkScope::Selective { ref maps } if maps.iter().any(|m| m.eq_ignore_ascii_case("mc_m1")))
        });
        let has_native = options.vpk_scopes.iter().any(|s| s.path.ends_with("native_skin.vpk"));
        let has_toggled = options.vpk_scopes.iter().any(|s| s.path.ends_with("toggle_skin.vpk"));
        assert!(has_camp, "Main Menu HEAD campaign scope must be supplied: {:?}", options.vpk_scopes);
        assert!(has_native, "Main Menu HEAD skin/global scope must be supplied: {:?}", options.vpk_scopes);
        assert!(has_toggled, "newly toggled addon scope must be supplied: {:?}", options.vpk_scopes);
        true
    }));
}

#[tokio::test]
async fn hotplug_toggle_and_manual_sync_succeed_with_gbk_and_utf16_addonlist() {
    let env = HotplugTestEnv::new().with_locks();
    let cjk_enabled = env.skin("求生之路.vpk", "Left 4 Dead CN");
    env.skin("中文皮肤.vpk", "CN Skin Unchecked");
    env.skin("extra_mod.vpk.disabled", "Extra Mod");
    fs::create_dir_all(env.loading("未解包目录")).unwrap();

    // Seed `addonlist.txt` with real L4D2 GBK (CP936) bytes for CJK filenames.
    let gbk_addonlist = b"\"AddonList\"\n{\n\t\"\xc7\xf3\xc9\xfa\xd6\xae\xc2\xb7.vpk\"\t\t\"1\"\n\t\"\xd6\xd0\xce\xc4\xc6\xa4\xb7\xf4.vpk\"\t\t\"0\"\n\t\"\xce\xb4\xbd\xe2\xb0\xfc\xc4\xbf\xc2\xbc\"\t\t\"0\"\n}\n";
    fs::write(&env.addonlist_path, gbk_addonlist).unwrap();
    let vanilla_pak = env.pak01();

    env.insecure(19804).mount_all(&[&cjk_enabled, &vanilla_pak]);
    env.scan();
    let (cjk_enabled_id, extra_id) = (
        env.id_by_title("Left 4 Dead CN"),
        env.id_by_title("Extra Mod"),
    );

    // 1. Disabling `求生之路.vpk` while L4D2 is attached must read the GBK `addonlist.txt`,
    //    unmount the locked VPK, update disk + `addonlist.txt`, and apply hotplug cleanly.
    assert_eq!(
        env.toggle_one(&cjk_enabled_id, false).items[0].outcome,
        AddonOperationOutcome::Applied
    );
    assert!(env.loading("求生之路.vpk.disabled").is_file());
    assert!(env
        .has_apply_call(|unmount, _, _, _, _| unmount.iter().any(|p| p.ends_with("求生之路.vpk"))));
    let parsed_after_disable =
        AddonListFile::read_with_probe(&env.addonlist_path, |key| env.loading(key).exists())
            .unwrap();
    assert_eq!(
        parsed_after_disable.entries,
        vec![
            ("中文皮肤.vpk".to_string(), false),
            ("未解包目录".to_string(), false)
        ],
        "GBK addonlist hotplug must preserve player-unchecked CJK VPKs and unpacked folders"
    );
    assert!(
        !env.is_mounted("中文皮肤.vpk"),
        "player-unchecked 中文皮肤.vpk must remain unmounted"
    );

    // 2. Enabling `extra_mod.vpk` and running manual sync with a UTF-16LE `addonlist.txt`
    //    must also decode cleanly and preserve `"0"` flags.
    assert_eq!(
        env.toggle_one(&extra_id, true).items[0].outcome,
        AddonOperationOutcome::Applied
    );

    let utf16_text = "\"AddonList\"\n{\n\t\"中文皮肤.vpk\"\t\t\"0\"\n\t\"extra_mod.vpk\"\t\t\"1\"\n\t\"未解包目录\"\t\t\"0\"\n}\n";
    let mut utf16le = vec![0xFF, 0xFE];
    for unit in utf16_text.encode_utf16() {
        utf16le.extend_from_slice(&unit.to_le_bytes());
    }
    fs::write(&env.addonlist_path, &utf16le).unwrap();

    let sync_report = env.sync(true).await;
    assert!(sync_report.applied);
    assert!(sync_report
        .mounted_vpks
        .iter()
        .any(|p| p.ends_with("extra_mod.vpk")));
    assert!(!sync_report
        .mounted_vpks
        .iter()
        .any(|p| p.ends_with("中文皮肤.vpk")));
    let parsed_after_utf16 =
        AddonListFile::read_with_probe(&env.addonlist_path, |key| env.loading(key).exists())
            .unwrap();
    assert_eq!(
        parsed_after_utf16.entries,
        vec![
            ("中文皮肤.vpk".to_string(), false),
            ("extra_mod.vpk".to_string(), true),
            ("未解包目录".to_string(), false),
        ]
    );
}
