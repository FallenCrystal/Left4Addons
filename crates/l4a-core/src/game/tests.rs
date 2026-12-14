use super::*;
use l4a_protocol::{AppConfig, GameInstanceState, GameSessionPhase, LaunchGameRequest};
use std::sync::Arc;

#[test]
fn direct_launch_args_do_not_force_insecure_and_preserve_user_flags() {
    let cfg = AppConfig {
        game_launch_args: "-dev -novid".into(),
        inherit_steam_launch_args: false,
        ..Default::default()
    };
    let args_without_insecure = build_direct_launch_args(
        &cfg,
        &LaunchGameRequest {
            extra_args: None,
            map: Some("c1m1_hotel".into()),
        },
    );
    assert_eq!(
        args_without_insecure,
        vec![
            "-steam",
            "-game",
            "left4dead2",
            "-dev",
            "-novid",
            "+map",
            "c1m1_hotel",
        ]
    );
}

#[test]
fn user_extra_tokens_deduplicate_flags_and_format_map_command() {
    let cfg = AppConfig {
        game_launch_args: "-novid -novid".into(),
        ..Default::default()
    };
    let args = build_user_extra_tokens(
        &cfg,
        &LaunchGameRequest {
            extra_args: None,
            map: Some("+map c1m1_hotel versus".into()),
        },
    );
    assert_eq!(args, vec!["-novid", "+map", "c1m1_hotel", "versus"]);
}

#[test]
fn refresh_during_inflight_mutation_preserves_main_menu_phase() {
    let installation = tempfile::tempdir().unwrap();
    let executable = installation.path().join("left4dead2.exe");
    std::fs::write(&executable, b"fake game executable").unwrap();
    let exe_path = executable.to_string_lossy().into_owned();
    let hook = Arc::new(mock::MockGameHookBridge::new());
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 5501,
        exe_path: Some(exe_path.clone()),
        engine_ready: true,
    });
    let manager = GameInstanceManager::new(hook, Arc::new(crate::engine::NullEventSink));
    let cfg = AppConfig {
        enable_hotplug: true,
        enable_live_hotplug: true,
        game_exe_path: Some(exe_path),
        ..Default::default()
    };

    let initial = manager.refresh_status(&cfg);
    assert_eq!(initial.state, GameInstanceState::HookReady);
    assert_eq!(initial.phase, GameSessionPhase::MainMenu);

    let _guard = manager.enter_mutation_rpc();
    let during_mutation = manager.refresh_status(&cfg);
    assert_eq!(during_mutation.state, GameInstanceState::HookReady);
    assert_eq!(
        during_mutation.phase,
        GameSessionPhase::MainMenu,
        "background monitor refresh during an in-flight mutation RPC must not flicker to LoadingMap"
    );
}

#[test]
fn unexpected_hook_drop_and_failed_detach_do_not_hide_hook_state() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("left4dead2.exe");
    std::fs::write(&exe, b"fake").unwrap();
    let exe_str = exe.to_string_lossy().into_owned();
    let hook = Arc::new(mock::MockGameHookBridge::new());
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 6601,
        exe_path: Some(exe_str.clone()),
        engine_ready: true,
    });
    let manager = GameInstanceManager::new(hook.clone(), Arc::new(crate::engine::NullEventSink));
    let cfg = AppConfig {
        enable_hotplug: true,
        enable_live_hotplug: true,
        game_exe_path: Some(exe_str),
        ..Default::default()
    };

    let attached = manager.refresh_status(&cfg);
    assert_eq!(attached.state, GameInstanceState::HookReady);

    // Simulate hook DLL disappearing from the process unexpectedly while connected/running.
    hook.detach_hook(6601).unwrap();
    let mut live_off_cfg = cfg.clone();
    live_off_cfg.enable_live_hotplug = false;
    let dropped = manager.refresh_status(&live_off_cfg);
    assert_eq!(
        dropped.state,
        GameInstanceState::RunningInsecureUnattached,
        "grace snapshot must not claim HookReady when hook_is_present is false"
    );
    assert!(!dropped.hook_attached);

    // Reattach and simulate detach_hook failure -> state must surface Error instead of false clean detach.
    let attached2 = manager.refresh_status(&cfg);
    assert_eq!(attached2.state, GameInstanceState::HookReady);
    hook.set_detach_error(Some("game.errors.hookDetachConflict".into()));
    assert!(manager.detach_manual(&cfg).is_err());
    assert_eq!(manager.cached_status().state, GameInstanceState::Error);

    let mut disabled_cfg = cfg;
    disabled_cfg.enable_hotplug = false;
    let err_status = manager.refresh_status(&disabled_cfg);
    assert_eq!(err_status.state, GameInstanceState::Error);
    assert!(err_status.hook_attached);
}

#[test]
fn resolves_game_hook_dll_from_l4a_hooks_dir_and_blocks_unanchored_parent_planting() {
    let dir = tempfile::tempdir().unwrap();
    let parent_downloads = dir.path().join("Downloads");
    let exe_dir = parent_downloads.join("Left4Addons");
    let runtime_hooks = exe_dir.join("l4a").join("hooks");
    let search_dirs = default_hooks_search_dirs(Some(&exe_dir), &runtime_hooks);
    assert_eq!(search_dirs, vec![exe_dir.join("l4a").join("hooks")]);

    // Legacy `./hook/l4a-game-hook.dll` and unanchored parent `Downloads/l4a/hooks/...` must not be picked up.
    let legacy_dir = exe_dir.join("hook");
    std::fs::create_dir_all(&legacy_dir).unwrap();
    std::fs::write(legacy_dir.join("l4a-game-hook.dll"), b"legacy").unwrap();
    let planted_parent_hooks = parent_downloads.join("l4a").join("hooks");
    std::fs::create_dir_all(&planted_parent_hooks).unwrap();
    std::fs::write(planted_parent_hooks.join("l4a-game-hook.dll"), b"planted").unwrap();

    assert_eq!(
        resolve_hook_dll_source_from_dirs(&search_dirs, &exe_dir, Some(&parent_downloads), false),
        None
    );
    assert_eq!(
        resolve_hook_dll_source_from_dirs(&search_dirs, &exe_dir, Some(&parent_downloads), true),
        None
    );

    // Verified Cargo workspace root fallback works in dev mode (`allow_dev_workspace_fallback = true`),
    // and remains disabled in release mode (`false`).
    let fake_ws = dir.path().join("ws");
    let ws_marker = fake_ws
        .join("crates")
        .join("l4a-game-hook")
        .join("Cargo.toml");
    std::fs::create_dir_all(ws_marker.parent().unwrap()).unwrap();
    std::fs::write(&ws_marker, b"[package]\nname = \"l4a-game-hook\"\n").unwrap();
    let ws_built_dll =
        fake_ws.join("src-tauri/target/game-hook/i686-pc-windows-msvc/debug/l4a_game_hook.dll");
    std::fs::create_dir_all(ws_built_dll.parent().unwrap()).unwrap();
    std::fs::write(&ws_built_dll, b"dev-built").unwrap();
    let dev_exe_dir = fake_ws.join("target").join("debug");
    let dev_search_dirs =
        default_hooks_search_dirs(Some(&dev_exe_dir), &fake_ws.join("l4a").join("hooks"));
    assert_eq!(
        resolve_hook_dll_source_from_dirs(&dev_search_dirs, &dev_exe_dir, None, false),
        None
    );
    assert_eq!(
        resolve_hook_dll_source_from_dirs(&dev_search_dirs, &dev_exe_dir, None, true),
        Some(ws_built_dll)
    );

    // Separate fallback runtime hooks dir (e.g. dev mode or fallback `%APPDATA%/.../l4a/hooks`).
    let fallback_hooks = dir.path().join("runtime-l4a").join("hooks");
    let dual_dirs = default_hooks_search_dirs(Some(&exe_dir), &fallback_hooks);
    assert_eq!(
        dual_dirs,
        vec![exe_dir.join("l4a").join("hooks"), fallback_hooks.clone()]
    );

    std::fs::create_dir_all(&fallback_hooks).unwrap();
    let fallback_dll = fallback_hooks.join("l4a-game-hook.dll");
    std::fs::write(&fallback_dll, b"fallback").unwrap();
    assert_eq!(
        resolve_hook_dll_source_from_dirs(&dual_dirs, &exe_dir, None, false),
        Some(fallback_dll)
    );

    std::fs::create_dir_all(&runtime_hooks).unwrap();
    let primary_dll = runtime_hooks.join("l4a-game-hook.dll");
    std::fs::write(&primary_dll, b"primary").unwrap();
    assert_eq!(
        resolve_hook_dll_source_from_dirs(&dual_dirs, &exe_dir, None, false),
        Some(primary_dll)
    );
}
