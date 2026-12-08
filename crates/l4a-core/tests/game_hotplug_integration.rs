use l4a_core::db::LocalDb;
use l4a_core::game::mock::{MockGameHookBridge, MockHookCall};
use l4a_core::game::DiscoveredGameProcess;
use l4a_core::{AppPaths, CoreError, EventSink, L4aEngine};
use l4a_mirror::MirrorRouter;
use l4a_protocol::{
    AppConfig, CoreEvent, GameInstanceState, GameSessionPhase, LaunchGameRequest, LoadoutProfile,
    ProfileId, ReconcileAction, WorkshopId,
};
use l4a_steam::MockSteamBridge;
use l4a_vpk::{generate_dummy_vpk, write_vpk, AddonListFile, DummySpec, VpkFileToWrite};
use l4a_workshop::{
    SourceRoutingPolicy, SteamBridgeProvider, WebScraperPlaceholderProvider, WorkshopResolver,
};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tempfile::tempdir;

#[derive(Default)]
struct RecordedEvents(Mutex<Vec<CoreEvent>>);

impl RecordedEvents {
    fn drain(&self) -> Vec<CoreEvent> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

impl EventSink for RecordedEvents {
    fn emit(&self, event: CoreEvent) {
        self.0.lock().unwrap().push(event);
    }
}

fn write_custom_vpk(
    path: &Path,
    title: &str,
    map_code: Option<&str>,
    include_material: bool,
    include_sound: bool,
    include_model: bool,
) {
    let campaign_flag = if map_code.is_some() { "1" } else { "0" };
    let addoninfo = format!(
        "\"AddonInfo\"\n{{\n    \"addonSteamAppID\" \"550\"\n    \"addonversion\" \"1.0\"\n    \"addontitle\" \"{title}\"\n    \"addonauthor\" \"Tester\"\n    \"addonContent_Campaign\" \"{campaign_flag}\"\n}}\n"
    );
    let mut entries = vec![VpkFileToWrite {
        ext: "txt".into(),
        path: "".into(),
        filename: "addoninfo".into(),
        content: addoninfo.into_bytes(),
    }];
    if let Some(code) = map_code {
        let mission = format!(
            "\"mission\"\n{{\n    \"Name\" \"{code}\"\n    \"modes\"\n    {{\n        \"coop\"\n        {{\n            \"1\" {{ \"Map\" \"{code}\" \"DisplayName\" \"{title}\" }}\n        }}\n    }}\n}}\n"
        );
        entries.push(VpkFileToWrite {
            ext: "txt".into(),
            path: "missions".into(),
            filename: code.into(),
            content: mission.into_bytes(),
        });
        entries.push(VpkFileToWrite {
            ext: "bsp".into(),
            path: "maps".into(),
            filename: code.into(),
            content: b"FAKE_BSP".to_vec(),
        });
    }
    if include_material {
        entries.push(VpkFileToWrite {
            ext: "vmt".into(),
            path: "materials/models/weapons".into(),
            filename: "skin".into(),
            content: b"VertexLitGeneric {}".to_vec(),
        });
    }
    if include_sound {
        entries.push(VpkFileToWrite {
            ext: "wav".into(),
            path: "sound/weapons".into(),
            filename: "shot".into(),
            content: b"RIFF....WAVE".to_vec(),
        });
    }
    if include_model {
        entries.push(VpkFileToWrite {
            ext: "mdl".into(),
            path: "models/weapons".into(),
            filename: "v_rifle".into(),
            content: b"IDST0".to_vec(),
        });
    }
    write_vpk(path, &entries).unwrap();
}

fn setup_fake_game_layout(root: &Path) -> (std::path::PathBuf, std::path::PathBuf, AppConfig) {
    let game_root = root.join("Left 4 Dead 2");
    let mod_dir = game_root.join("left4dead2");
    let loading_dir = mod_dir.join("addons");
    let workshop_dir = loading_dir.join("workshop");
    fs::create_dir_all(&workshop_dir).unwrap();
    let exe_path = game_root.join("left4dead2.exe");
    fs::write(&exe_path, b"MZ_FAKE_L4D2").unwrap();
    fs::write(mod_dir.join("addonlist.txt"), "\"AddonList\"\n{\n}\n").unwrap();

    let cfg = AppConfig {
        loading_dir: loading_dir.to_string_lossy().into_owned(),
        workshop_dir: workshop_dir.to_string_lossy().into_owned(),
        enable_hotplug: true,
        enable_live_hotplug: true,
        ..Default::default()
    };
    (exe_path, mod_dir, cfg)
}

fn make_engine_with_hook(
    root: &Path,
    config: AppConfig,
    hook_bridge: Arc<MockGameHookBridge>,
    events: Arc<RecordedEvents>,
) -> L4aEngine {
    let paths = AppPaths::from_runtime_dir(root.join("runtime"));
    let db = Arc::new(LocalDb::open(&paths.db_path).unwrap());
    let mirror = Arc::new(MirrorRouter::empty());
    let steam_bridge = Arc::new(MockSteamBridge::new(false));
    let resolver = Arc::new(WorkshopResolver::new(
        vec![
            Arc::new(WebScraperPlaceholderProvider::placeholder()),
            Arc::new(SteamBridgeProvider::new(steam_bridge.clone())),
        ],
        SourceRoutingPolicy::default(),
    ));
    L4aEngine::with_dependencies_and_game_hook(
        paths,
        db,
        config,
        mirror,
        steam_bridge,
        resolver,
        hook_bridge,
        events,
    )
    .unwrap()
}

#[test]
fn hotplug_releases_os_file_locks_on_toggle_profile_rename_and_delete() {
    let dir = tempdir().unwrap();
    let (exe_path, mod_dir, cfg) = setup_fake_game_layout(dir.path());
    let addons_dir = std::path::PathBuf::from(&cfg.loading_dir);

    let skin_vpk = addons_dir.join("ak47_skin.vpk");
    let sound_disabled = addons_dir.join("gun_sound.vpk.disabled");
    write_custom_vpk(&skin_vpk, "AK47 Skin", None, true, false, false);
    write_custom_vpk(&sound_disabled, "Gun Sound", None, false, true, false);

    let hook = Arc::new(MockGameHookBridge::new());
    hook.set_hold_real_os_locks(true);
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 5500,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });
    hook.mount_and_lock_vpks(&[skin_vpk.to_string_lossy().into_owned()]);

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg, hook.clone(), events.clone());
    let snap = engine.scan().unwrap();
    assert_eq!(snap.addons.len(), 2);

    let skin_id = snap
        .addons
        .iter()
        .find(|a| a.title == "AK47 Skin")
        .unwrap()
        .id
        .clone();
    let sound_id = snap
        .addons
        .iter()
        .find(|a| a.title == "Gun Sound")
        .unwrap()
        .id
        .clone();

    // 1. 禁用被模拟游戏句柄锁定的 ak47_skin.vpk：若未先调用 UnmountVpks 释放锁，Windows 上将报 OS error 32
    let toggle_report = engine
        .toggle_addons(std::slice::from_ref(&skin_id), false, false)
        .unwrap();
    assert!(toggle_report.refresh_error.is_none());
    assert!(addons_dir.join("ak47_skin.vpk.disabled").is_file());

    let calls = hook.calls();
    assert!(calls
        .iter()
        .any(|c| matches!(c, MockHookCall::UnmountVpks { pid: 5500, paths } if !paths.is_empty())));
    assert!(calls.iter().any(|c| matches!(c, MockHookCall::ApplyHotplug { pid: 5500, unmount_vpks, .. } if unmount_vpks.len() == 1)));

    // 2. 通过预设方案一键热切换启用 gun_sound.vpk（同时保持 ak47_skin 禁用）
    let profile = engine
        .save_profile(LoadoutProfile {
            id: ProfileId::new("sound-only").unwrap(),
            name: "Sound Only".into(),
            description: String::new(),
            enabled_addon_ids: vec![sound_id.clone()],
        })
        .unwrap();
    let profile_report = engine.apply_profile(&profile.id).unwrap();
    assert_eq!(profile_report.enabled_count, 1);
    assert!(addons_dir.join("gun_sound.vpk").is_file());

    // 主菜单下应同步更新 addonlist.txt
    let addonlist =
        AddonListFile::parse(&fs::read_to_string(mod_dir.join("addonlist.txt")).unwrap());
    assert_eq!(addonlist.entries, vec![("gun_sound.vpk".to_string(), true)]);

    // 3. 在线重命名已挂载且锁定的 gun_sound.vpk -> custom_sound.vpk
    let rename_report = engine
        .apply_renames(&[(sound_id.clone(), "custom_sound.vpk".to_string())])
        .unwrap();
    assert!(rename_report.refresh_error.is_none());
    assert!(addons_dir.join("custom_sound.vpk").is_file());
    assert!(hook
        .snapshot()
        .mounted_vpks
        .iter()
        .any(|p| p.ends_with("custom_sound.vpk")));

    // 4. 在线删除已挂载且锁定的 custom_sound.vpk
    let del_report = engine
        .delete_addons(std::slice::from_ref(&sound_id), true, true)
        .unwrap();
    assert!(del_report.refresh_error.is_none());
    assert!(!addons_dir.join("custom_sound.vpk").exists());
    assert!(hook.snapshot().mounted_vpks.is_empty());

    let recorded = events.drain();
    assert!(recorded
        .iter()
        .any(|ev| matches!(ev, CoreEvent::AddonHotplugApplied { .. })));
    assert!(recorded
        .iter()
        .any(|ev| matches!(ev, CoreEvent::GameInstanceStatusChanged { .. })));
}

#[test]
fn in_game_hotplug_guards_active_bsp_and_triggers_targeted_subsystem_reloads() {
    let dir = tempdir().unwrap();
    let (exe_path, _mod_dir, cfg) = setup_fake_game_layout(dir.path());
    let addons_dir = std::path::PathBuf::from(&cfg.loading_dir);

    let campaign_vpk = addons_dir.join("uz_crash.vpk");
    let model_skin_disabled = addons_dir.join("rifle_pack.vpk.disabled");
    write_custom_vpk(
        &campaign_vpk,
        "Crash Course Custom",
        Some("uz_crash_m1"),
        false,
        false,
        false,
    );
    write_custom_vpk(&model_skin_disabled, "Rifle Pack", None, true, true, true);

    let hook = Arc::new(MockGameHookBridge::new());
    hook.set_hold_real_os_locks(true);
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 6600,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });
    hook.set_in_game_map(true, true, "uz_crash_m1");
    hook.mount_and_lock_vpks(&[campaign_vpk.to_string_lossy().into_owned()]);

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg, hook.clone(), events.clone());
    let snap = engine.scan().unwrap();

    let campaign_id = snap
        .addons
        .iter()
        .find(|a| a.maps.iter().any(|m| m.code == "uz_crash_m1"))
        .unwrap()
        .id
        .clone();
    let rifle_id = snap
        .addons
        .iter()
        .find(|a| a.title == "Rifle Pack")
        .unwrap()
        .id
        .clone();

    // 对局内禁止禁用当前正在运行的地图包
    let err = engine
        .toggle_addons(std::slice::from_ref(&campaign_id), false, false)
        .unwrap_err();
    assert!(matches!(err, CoreError::Conflict(msg) if msg.contains("uz_crash_m1")));
    assert!(campaign_vpk.is_file());

    // 对局内启用材质+音效+模型模组应实时头插挂载 VPK（排在 pak01_dir.vpk 之前）并执行 r_flushlod 同步重建模型缓存
    let vanilla_pak = dir
        .path()
        .join("Left 4 Dead 2")
        .join("left4dead2")
        .join("pak01_dir.vpk");
    fs::write(&vanilla_pak, b"VANILLA").unwrap();
    hook.mount_and_lock_vpks(&[vanilla_pak.to_string_lossy().into_owned()]);

    // 同时在 workshop/ 放置一个 Dummy v2 占位包，验证热插拔绝不会把 Dummy 占位包挂载进 m_VPKFiles
    let dummy_vpk = addons_dir.join("workshop").join("2619178067.vpk");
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
    engine.scan().unwrap();

    events.drain();
    engine
        .toggle_addons(std::slice::from_ref(&rifle_id), true, false)
        .unwrap();
    let status = engine.get_game_instance_status();
    assert_eq!(status.state, GameInstanceState::HookReady);
    assert_eq!(status.phase, GameSessionPhase::InGame);
    assert_eq!(status.current_map.as_deref(), Some("uz_crash_m1"));
    assert!(status.pending_main_menu_sync);

    let snap_after_enable = hook.snapshot();
    assert!(
        snap_after_enable.mounted_vpks[0].ends_with("rifle_pack.vpk"),
        "newly hot-plugged addon must be mounted at index 0 ahead of pak01_dir.vpk"
    );
    assert!(
        !snap_after_enable
            .mounted_vpks
            .iter()
            .any(|p| p.contains("2619178067.vpk")),
        "Dummy v2 placeholder VPK must never be mounted into m_VPKFiles"
    );

    let hotplug_events: Vec<_> = events
        .drain()
        .into_iter()
        .filter_map(|ev| match ev {
            CoreEvent::AddonHotplugApplied { report } => Some(report),
            _ => None,
        })
        .collect();
    assert_eq!(hotplug_events.len(), 1);
    let report = &hotplug_events[0];
    assert!(report.deferred_to_main_menu);
    assert!(report
        .executed_commands
        .iter()
        .any(|c| c.contains("r_flushlod") && c.contains("mat_reloadallmaterials")));
    assert!(report
        .executed_commands
        .iter()
        .any(|c| c.contains("snd_async_flush")));

    // 再次禁用该含 .mdl 的武器模组时，同样必须触发 r_flushlod 清空旧 studiohdr_t 缓存以防 GetHardwareData 校验和崩溃
    events.drain();
    engine
        .toggle_addons(std::slice::from_ref(&rifle_id), false, false)
        .unwrap();
    let disable_events: Vec<_> = events
        .drain()
        .into_iter()
        .filter_map(|ev| match ev {
            CoreEvent::AddonHotplugApplied { report } => Some(report),
            _ => None,
        })
        .collect();
    assert_eq!(disable_events.len(), 1);
    assert!(disable_events[0]
        .executed_commands
        .iter()
        .any(|c| c.contains("r_flushlod")));
    assert!(!hook
        .snapshot()
        .mounted_vpks
        .iter()
        .any(|p| p.contains("2619178067.vpk")));
}

#[tokio::test]
async fn secured_game_is_never_injected_and_launch_detach_reattach_lifecycle_works() {
    let dir = tempdir().unwrap();
    let (exe_path, _mod_dir, cfg) = setup_fake_game_layout(dir.path());
    let hook = Arc::new(MockGameHookBridge::new());
    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg, hook.clone(), events);

    // 1. 检测到未带 -insecure 的正常正版实例：严格拒绝注入，且阻止禁用在游戏启动时就已启用的 VPK
    let locked_vpk = Path::new(&engine.config().loading_dir).join("locked_by_vac.vpk");
    write_custom_vpk(&locked_vpk, "Locked Mod", None, true, false, false);
    let snap = engine.scan().unwrap();
    let locked_id = snap.addons[0].id.clone();

    hook.set_process(DiscoveredGameProcess::SecuredInstance {
        pid: 9001,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
    });
    let secured_status = engine.get_game_instance_status();
    assert_eq!(secured_status.state, GameInstanceState::RunningSecured);
    assert!(!secured_status.insecure_mode);
    assert!(!secured_status.hook_attached);
    assert!(!secured_status.can_attach_hook);

    let attach_err = engine.attach_game_hook().await.unwrap_err();
    assert!(
        matches!(attach_err, CoreError::Unsupported(msg) if msg == "game.errors.insecureRequired")
    );
    assert!(hook.calls().is_empty());

    let disable_err = engine
        .toggle_addons(std::slice::from_ref(&locked_id), false, false)
        .unwrap_err();
    assert!(
        matches!(disable_err, CoreError::Conflict(msg) if msg == "game.errors.unhookedStartupVpkLocked")
    );

    // 2. 游戏退出后，通过 Steam 继承启动参数 (-insecure) 启动并自动挂载 Hook
    let fake_steam_exe = dir.path().join("steam.exe");
    fs::write(&fake_steam_exe, b"MZ_FAKE_STEAM").unwrap();
    hook.set_process(DiscoveredGameProcess::NotRunning);
    hook.set_steam_exe(Some(fake_steam_exe));
    hook.set_steam_launch_options(Some("-insecure -console".into()));
    let launch_status = engine
        .launch_game(LaunchGameRequest {
            extra_args: Some("-novid".into()),
            map: Some("c2m1_highway".into()),
        })
        .await
        .unwrap();
    assert_eq!(launch_status.state, GameInstanceState::Launching);
    assert!(hook.calls().iter().any(|c| matches!(
        c,
        MockHookCall::LaunchViaSteam { extra_args, .. }
            if extra_args.iter().any(|a| a == "-novid")
                && extra_args.iter().any(|a| a == "+map")
                && extra_args.iter().any(|a| a == "c2m1_highway")
    )));

    let attached_status = engine.get_game_instance_status();
    assert_eq!(attached_status.state, GameInstanceState::HookReady);
    assert!(attached_status.hook_attached);
    assert!(!attached_status.can_attach_hook);

    // 3. 手动强制同步热重载
    let manual_sync = engine.sync_game_hotplug(true).await.unwrap();
    assert!(manual_sync.applied);

    // 4. 手动安全脱钩后，同一 PID 不应被后台轮询自动重注，且暴露 can_attach_hook 供标题栏插头按钮直接挂载
    let detached = engine.detach_game_hook().await.unwrap();
    assert_eq!(detached.state, GameInstanceState::RunningInsecureUnattached);
    assert!(!detached.hook_attached);
    assert!(detached.can_attach_hook);
    assert_eq!(
        engine.get_game_instance_status().state,
        GameInstanceState::RunningInsecureUnattached
    );

    let reattached = engine.attach_game_hook().await.unwrap();
    assert_eq!(reattached.state, GameInstanceState::HookReady);
    assert!(reattached.hook_attached);
    assert!(!reattached.can_attach_hook);
}

#[tokio::test]
async fn in_game_hotplug_excludes_other_campaigns_bundled_assets_from_leaking_into_active_map() {
    let dir = tempdir().unwrap();
    let (exe_path, _mod_dir, cfg) = setup_fake_game_layout(dir.path());
    let addons_dir = std::path::PathBuf::from(&cfg.loading_dir);

    // 模拟已启用的「宜昌市」战役包（含 missions/yichangshi.txt 与农夫山泉替换止痛药模型），
    // 游戏进入 c2m1_highway 时 ShouldLoadAddons 按原生规则未挂载该战役包。
    let yichang_vpk = addons_dir.join("2802325803_yichang.vpk");
    write_custom_vpk(
        &yichang_vpk,
        "Yichang City",
        Some("yichang01"),
        true,
        false,
        true,
    );

    // 模拟另一个待在对局内启用的非当前地图战役包（Back To School）
    let bts_disabled = addons_dir.join("bts_campaign.vpk.disabled");
    write_custom_vpk(
        &bts_disabled,
        "Back To School",
        Some("bts01"),
        true,
        false,
        true,
    );

    // 模拟待在对局内热加载的普通角色/武器模型包（无 missions/modes/bsp）
    let model_disabled = addons_dir.join("survivor_model.vpk.disabled");
    write_custom_vpk(&model_disabled, "Survivor Model", None, true, false, true);

    let vanilla_pak = dir
        .path()
        .join("Left 4 Dead 2")
        .join("left4dead2")
        .join("pak01_dir.vpk");
    fs::write(&vanilla_pak, b"VANILLA").unwrap();

    let hook = Arc::new(MockGameHookBridge::new());
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 7788,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });
    hook.set_in_game_map(true, true, "c2m1_highway");
    hook.mount_and_lock_vpks(&[vanilla_pak.to_string_lossy().into_owned()]);

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg, hook.clone(), events.clone());
    let snap = engine.scan().unwrap();

    let model_id = snap
        .addons
        .iter()
        .find(|a| a.title == "Survivor Model")
        .unwrap()
        .id
        .clone();
    let bts_id = snap
        .addons
        .iter()
        .find(|a| a.title == "Back To School")
        .unwrap()
        .id
        .clone();

    // 1. 在 c2m1_highway 内热启用普通模型包：仅挂载 survivor_model.vpk，绝不把已启用的宜昌市战役包挂入当前地图
    events.drain();
    engine
        .toggle_addons(std::slice::from_ref(&model_id), true, false)
        .unwrap();
    let mounted_after_model = hook.snapshot().mounted_vpks;
    assert!(mounted_after_model
        .iter()
        .any(|p| p.ends_with("survivor_model.vpk")));
    assert!(
        !mounted_after_model
            .iter()
            .any(|p| p.ends_with("2802325803_yichang.vpk")),
        "Yichang campaign VPK must remain unmounted on c2m1_highway"
    );

    // 2. 在 c2m1_highway 内启用另一张非当前战役包（Back To School）：磁盘改为 .vpk，但跳过挂载进当前地图并给出延迟提示
    events.drain();
    engine
        .toggle_addons(std::slice::from_ref(&bts_id), true, false)
        .unwrap();
    assert!(addons_dir.join("bts_campaign.vpk").is_file());
    assert!(!hook
        .snapshot()
        .mounted_vpks
        .iter()
        .any(|p| p.ends_with("bts_campaign.vpk")));
    let bts_reports: Vec<_> = events
        .drain()
        .into_iter()
        .filter_map(|ev| match ev {
            CoreEvent::AddonHotplugApplied { report } => Some(report),
            _ => None,
        })
        .collect();
    assert_eq!(bts_reports.len(), 1);
    assert!(bts_reports[0].mounted_vpks.is_empty());
    assert!(bts_reports[0]
        .warnings
        .iter()
        .any(|w| w == "game.warnings.selectiveCampaignDeferred"));

    // 3. 手动热重载同步（含全量重载自动剔除误挂的非当前战役包）：
    let normal_sync = engine.sync_game_hotplug(false).await.unwrap();
    assert!(normal_sync.mounted_vpks.is_empty());
    assert!(!hook
        .snapshot()
        .mounted_vpks
        .iter()
        .any(|p| p.ends_with("2802325803_yichang.vpk")));

    hook.mount_and_lock_vpks(&[yichang_vpk.to_string_lossy().into_owned()]);
    let full_sync = engine.sync_game_hotplug(true).await.unwrap();
    assert!(full_sync.applied);
    assert!(
        !hook
            .snapshot()
            .mounted_vpks
            .iter()
            .any(|p| p.ends_with("2802325803_yichang.vpk")),
        "force_full_reload must evict stray foreign campaign VPKs from active map"
    );
    assert!(hook
        .snapshot()
        .mounted_vpks
        .iter()
        .any(|p| p.ends_with("survivor_model.vpk")));
}

#[tokio::test]
async fn in_game_hotplug_respects_server_versus_restrict_addons_and_sv_pure_policies() {
    let dir = tempdir().unwrap();
    let (exe_path, mod_dir, cfg) = setup_fake_game_layout(dir.path());
    let addons_dir = std::path::PathBuf::from(&cfg.loading_dir);

    let vanilla_pak = mod_dir.join("pak01_dir.vpk");
    fs::write(&vanilla_pak, b"VANILLA").unwrap();

    let ak_disabled = addons_dir.join("ak_skin.vpk.disabled");
    let sound_enabled = addons_dir.join("hit_sound.vpk");
    write_custom_vpk(&ak_disabled, "AK Skin", None, true, false, true);
    write_custom_vpk(&sound_enabled, "Hit Sound", None, false, true, false);

    let hook = Arc::new(MockGameHookBridge::new());
    hook.set_hold_real_os_locks(true);
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 8800,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });
    // 模拟连接进入默认对抗模式服务器（`SVC_ServerInfo::m_bIsVanilla = true`, `game_mode = "versus"`）
    hook.set_in_game_map(true, true, "c1m1_hotel");
    hook.set_server_policy(0, true, "versus");
    hook.mount_and_lock_vpks(&[vanilla_pak.to_string_lossy().into_owned()]);

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg, hook.clone(), events.clone());
    let snap = engine.scan().unwrap();

    let ak_id = snap
        .addons
        .iter()
        .find(|a| a.title == "AK Skin")
        .unwrap()
        .id
        .clone();

    let status_before = engine.get_game_instance_status();
    assert!(status_before.addons_restricted_by_server);
    assert!(status_before.server_vanilla_mode);
    assert_eq!(status_before.current_game_mode.as_deref(), Some("versus"));

    // 1. 在默认对抗模式下启用 AK 皮肤：磁盘文件正常重命名为 .vpk，但绝不挂载进游戏 m_VPKFiles，且发出清晰提示
    events.drain();
    engine
        .toggle_addons(std::slice::from_ref(&ak_id), true, false)
        .unwrap();
    assert!(addons_dir.join("ak_skin.vpk").is_file());
    assert!(
        !hook
            .snapshot()
            .mounted_vpks
            .iter()
            .any(|p| p.ends_with("ak_skin.vpk")),
        "default Versus server (RestrictAddons) must block hot-mounting third-party addons"
    );

    let toggle_reports: Vec<_> = events
        .drain()
        .into_iter()
        .filter_map(|ev| match ev {
            CoreEvent::AddonHotplugApplied { report } => Some(report),
            _ => None,
        })
        .collect();
    assert_eq!(toggle_reports.len(), 1);
    assert!(toggle_reports[0].mounted_vpks.is_empty());
    assert!(toggle_reports[0].executed_commands.is_empty());
    assert!(toggle_reports[0]
        .warnings
        .iter()
        .any(|w| w.contains("serverRestrictedModeNamed") && w.contains("versus")));

    // 2. 点击“游戏内强制重载同步”同样遵循服务器限制：不挂载任何第三方 VPK，且若此前误挂了音效包则立即卸载恢复纯净
    hook.mount_and_lock_vpks(&[sound_enabled.to_string_lossy().into_owned()]);
    let sync_report = engine.sync_game_hotplug(true).await.unwrap();
    assert!(sync_report.mounted_vpks.is_empty());
    assert!(sync_report
        .unmounted_vpks
        .iter()
        .any(|p| p.ends_with("hit_sound.vpk")));
    assert_eq!(
        hook.snapshot().mounted_vpks,
        vec![vanilla_pak.to_string_lossy().into_owned()]
    );
    assert!(sync_report
        .warnings
        .iter()
        .any(|w| w.contains("serverRestrictedModeNamed")));

    // 3. 若服务器将 addonconfig 配置为允许对抗模组（`server_vanilla_mode = false`）但开启了 `sv_pure 2`，仍严格拦截第三方组件
    hook.set_server_policy(2, false, "versus");
    let pure_sync = engine.sync_game_hotplug(true).await.unwrap();
    assert!(pure_sync.mounted_vpks.is_empty());
    assert!(pure_sync
        .warnings
        .iter()
        .any(|w| w.contains("serverRestrictedPure") && w.contains("2")));

    // 4. 若服务器既未启用 RestrictAddons 且 `sv_pure 0`（如自定义社区娱乐对抗服），热重载正常挂载已启用模组
    hook.set_server_policy(0, false, "versus");
    let unrestricted_sync = engine.sync_game_hotplug(false).await.unwrap();
    assert_eq!(unrestricted_sync.mounted_vpks.len(), 2);
    assert!(hook
        .snapshot()
        .mounted_vpks
        .iter()
        .any(|p| p.ends_with("ak_skin.vpk")));
    assert!(hook
        .snapshot()
        .mounted_vpks
        .iter()
        .any(|p| p.ends_with("hit_sound.vpk")));
}

#[tokio::test]
async fn singleplayer_tail_mounted_campaigns_stay_behind_pak01_and_unlock_cleanly_without_model_reload(
) {
    let dir = tempdir().unwrap();
    let (exe_path, mod_dir, cfg) = setup_fake_game_layout(dir.path());
    let addons_dir = std::path::PathBuf::from(&cfg.loading_dir);

    let vanilla_pak = mod_dir.join("pak01_dir.vpk");
    fs::write(&vanilla_pak, b"VANILLA").unwrap();

    let yichang_vpk = addons_dir.join("2802325803_yichang.vpk");
    write_custom_vpk(
        &yichang_vpk,
        "Yichang City",
        Some("yichang01"),
        true,
        false,
        true,
    );
    let skin_disabled = addons_dir.join("ak_skin.vpk.disabled");
    write_custom_vpk(&skin_disabled, "AK Skin", None, true, false, false);

    let hook = Arc::new(MockGameHookBridge::new());
    hook.set_hold_real_os_locks(true);
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 8901,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });
    hook.set_in_game_map(true, true, "c1m1_hotel");
    hook.mount_and_lock_vpks(&[vanilla_pak.to_string_lossy().into_owned()]);
    hook.mount_tail_and_lock_vpks(&[yichang_vpk.to_string_lossy().into_owned()]);

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg, hook.clone(), events.clone());
    let snap = engine.scan().unwrap();

    let status0 = engine.get_game_instance_status();
    assert_eq!(status0.state, GameInstanceState::HookReady);
    assert_eq!(
        status0.mounted_vpk_count, 0,
        "tail-mounted dormant campaign behind pak01_dir.vpk must not count as active in-map mount"
    );

    let skin_id = snap
        .addons
        .iter()
        .find(|a| a.title == "AK Skin")
        .unwrap()
        .id
        .clone();
    let yichang_id = snap
        .addons
        .iter()
        .find(|a| a.title == "Yichang City")
        .unwrap()
        .id
        .clone();

    // 1. 单机/本地服在 c1m1_hotel 热启用皮肤：ak_skin 头插至 0，宜昌市战役保持在 pak01_dir.vpk 之后，绝不提权覆盖当前地图资产
    engine
        .toggle_addons(std::slice::from_ref(&skin_id), true, false)
        .unwrap();
    let mounted1 = hook.snapshot().mounted_vpks;
    assert_eq!(mounted1.len(), 3);
    assert!(mounted1[0].ends_with("ak_skin.vpk"));
    assert!(mounted1[1].ends_with("pak01_dir.vpk"));
    assert!(mounted1[2].ends_with("2802325803_yichang.vpk"));

    // 2. 强制全量对账同步同样不会驱逐或提权队尾休眠战役包
    let full_sync = engine.sync_game_hotplug(true).await.unwrap();
    assert!(full_sync.applied);
    let mounted2 = hook.snapshot().mounted_vpks;
    assert_eq!(mounted2.len(), 3);
    assert!(mounted2[0].ends_with("ak_skin.vpk"));
    assert!(mounted2[1].ends_with("pak01_dir.vpk"));
    assert!(mounted2[2].ends_with("2802325803_yichang.vpk"));

    // 3. 在对局中禁用该队尾休眠战役包：释放 OS 句柄锁完成改名，但因为未在头部生效，不触发 has_models (r_flushlod) 重载
    hook.clear_calls();
    engine
        .toggle_addons(std::slice::from_ref(&yichang_id), false, false)
        .unwrap();
    assert!(addons_dir.join("2802325803_yichang.vpk.disabled").is_file());
    let apply_hints = hook
        .calls()
        .into_iter()
        .find_map(|c| match c {
            MockHookCall::ApplyHotplug { hints, .. } => Some(hints),
            _ => None,
        })
        .expect("ApplyHotplug recorded");
    assert!(
        !apply_hints.has_models && !apply_hints.has_materials,
        "disabling a dormant tail-mounted campaign must not trigger model/material cache flush"
    );
}

#[test]
fn hotplug_preserves_custom_addonlist_priority_instead_of_alphabetical_db_order() {
    let dir = tempdir().unwrap();
    let (exe_path, mod_dir, cfg) = setup_fake_game_layout(dir.path());
    let addons_dir = std::path::PathBuf::from(&cfg.loading_dir);

    let z_high = addons_dir.join("z_high_prio.vpk");
    let a_low = addons_dir.join("a_low_prio.vpk");
    let m_new_disabled = addons_dir.join("m_new_skin.vpk.disabled");
    write_custom_vpk(&z_high, "Z High Priority", None, true, false, false);
    write_custom_vpk(&a_low, "A Low Priority", None, true, false, false);
    write_custom_vpk(&m_new_disabled, "M New Skin", None, true, false, false);

    // 用户在 addonlist.txt 中自定义将 z_high_prio 排在 a_low_prio 之前（高优先级覆盖）
    let addonlist_path = mod_dir.join("addonlist.txt");
    fs::write(
        &addonlist_path,
        "\"AddonList\"\n{\n\t\"z_high_prio.vpk\"\t\t\"1\"\n\t\"a_low_prio.vpk\"\t\t\"1\"\n}\n",
    )
    .unwrap();

    let vanilla_pak = mod_dir.join("pak01_dir.vpk");
    fs::write(&vanilla_pak, b"VANILLA").unwrap();

    let hook = Arc::new(MockGameHookBridge::new());
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 9012,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });
    // 按头插逆序使 m_VPKFiles 初始顺序为 [z_high_prio, a_low_prio, pak01_dir]
    hook.mount_and_lock_vpks(&[
        a_low.to_string_lossy().into_owned(),
        z_high.to_string_lossy().into_owned(),
        vanilla_pak.to_string_lossy().into_owned(),
    ]);

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg, hook.clone(), events);
    let snap = engine.scan().unwrap();
    let m_id = snap
        .addons
        .iter()
        .find(|a| a.title == "M New Skin")
        .unwrap()
        .id
        .clone();

    hook.clear_calls();
    engine
        .toggle_addons(std::slice::from_ref(&m_id), true, false)
        .unwrap();

    let desired = hook
        .calls()
        .into_iter()
        .find_map(|c| match c {
            MockHookCall::ApplyHotplug {
                desired_enabled_addon_vpks,
                ..
            } => Some(desired_enabled_addon_vpks),
            _ => None,
        })
        .expect("ApplyHotplug called");
    assert_eq!(desired.len(), 3);
    assert!(desired[0].ends_with("z_high_prio.vpk"));
    assert!(desired[1].ends_with("a_low_prio.vpk"));
    assert!(desired[2].ends_with("m_new_skin.vpk"));

    let mounted = hook.snapshot().mounted_vpks;
    assert!(mounted[0].ends_with("z_high_prio.vpk"));
    assert!(mounted[1].ends_with("a_low_prio.vpk"));
    assert!(mounted[2].ends_with("m_new_skin.vpk"));
    assert!(mounted[3].ends_with("pak01_dir.vpk"));

    let synced_list = AddonListFile::parse(&fs::read_to_string(&addonlist_path).unwrap());
    let keys: Vec<_> = synced_list.entries.into_iter().map(|(k, _)| k).collect();
    assert_eq!(
        keys,
        vec!["z_high_prio.vpk", "a_low_prio.vpk", "m_new_skin.vpk"]
    );
}

#[tokio::test]
async fn auto_attach_failure_backs_off_until_manual_attach_retries() {
    let dir = tempdir().unwrap();
    let (exe_path, _mod_dir, cfg) = setup_fake_game_layout(dir.path());
    let addons_dir = std::path::PathBuf::from(&cfg.loading_dir);
    let skin_disabled = addons_dir.join("retry_skin.vpk.disabled");
    write_custom_vpk(&skin_disabled, "Retry Skin", None, true, false, false);

    let hook = Arc::new(MockGameHookBridge::new());
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 9123,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });
    hook.set_attach_error(Some("模拟远程注入被拦截".into()));

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg, hook.clone(), events);
    let snap = engine.scan().unwrap();
    let skin_id = snap.addons[0].id.clone();

    let s1 = engine.get_game_instance_status();
    assert_eq!(s1.state, GameInstanceState::Error);
    let s2 = engine.get_game_instance_status();
    assert_eq!(s2.state, GameInstanceState::Error);
    engine
        .toggle_addons(std::slice::from_ref(&skin_id), true, false)
        .unwrap();

    let attach_attempts_during_backoff = hook
        .calls()
        .iter()
        .filter(|c| matches!(c, MockHookCall::EnsureAttached { pid: 9123 }))
        .count();
    assert_eq!(
        attach_attempts_during_backoff, 1,
        "auto-attach must back off after failure instead of spamming EnsureAttached on every poll/toggle"
    );

    // 用户点击“挂载 Hook”手动重试时立即清除退避并完成连接
    hook.set_attach_error(None);
    let manual_status = engine.attach_game_hook().await.unwrap();
    assert_eq!(manual_status.state, GameInstanceState::HookReady);
    let attach_attempts_after_manual = hook
        .calls()
        .iter()
        .filter(|c| matches!(c, MockHookCall::EnsureAttached { pid: 9123 }))
        .count();
    assert_eq!(attach_attempts_after_manual, 2);
}

#[tokio::test]
async fn disabling_live_hotplug_detaches_hook_while_manual_hook_still_unlocks_vpk_handles() {
    let dir = tempdir().unwrap();
    let (exe_path, _mod_dir, cfg) = setup_fake_game_layout(dir.path());
    let addons_dir = std::path::PathBuf::from(&cfg.loading_dir);
    let skin_vpk = addons_dir.join("locked_skin.vpk");
    write_custom_vpk(&skin_vpk, "Locked Skin", None, true, false, false);

    let hook = Arc::new(MockGameHookBridge::new());
    hook.set_hold_real_os_locks(true);
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 9234,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });
    hook.mount_and_lock_vpks(&[skin_vpk.to_string_lossy().into_owned()]);

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg.clone(), hook.clone(), events);
    let snap = engine.scan().unwrap();
    let skin_id = snap.addons[0].id.clone();

    assert_eq!(
        engine.get_game_instance_status().state,
        GameInstanceState::HookReady
    );

    // 1. 在设置中关闭 enable_live_hotplug 并保存：应主动卸载已挂载的 Hook
    let mut cfg_off = cfg.clone();
    cfg_off.enable_live_hotplug = false;
    engine.save_config(cfg_off.clone()).unwrap();
    assert!(hook
        .calls()
        .iter()
        .any(|c| matches!(c, MockHookCall::DetachHook { pid: 9234 })));
    assert_eq!(
        engine.get_game_instance_status().state,
        GameInstanceState::RunningInsecureUnattached
    );

    // 2. 在 enable_live_hotplug = false 下用户手动点击“挂载 Hook”，此时禁用模组仍须通过已挂载会话预卸载释放句柄锁
    assert_eq!(
        engine.attach_game_hook().await.unwrap().state,
        GameInstanceState::HookReady
    );
    hook.mount_and_lock_vpks(&[skin_vpk.to_string_lossy().into_owned()]);
    engine
        .toggle_addons(std::slice::from_ref(&skin_id), false, false)
        .unwrap();
    assert!(addons_dir.join("locked_skin.vpk.disabled").is_file());

    // 3. 手动卸载后再把 enable_live_hotplug 重新打开保存：应立即恢复自动挂载
    engine.detach_game_hook().await.unwrap();
    assert_eq!(
        engine.get_game_instance_status().state,
        GameInstanceState::RunningInsecureUnattached
    );
    let mut cfg_on = cfg_off;
    cfg_on.enable_live_hotplug = true;
    engine.save_config(cfg_on).unwrap();
    assert_eq!(
        engine.get_game_instance_status().state,
        GameInstanceState::HookReady
    );
}

#[test]
fn auto_reconcile_workshop_adoption_unlocks_and_hot_mounts_adopted_vpk() {
    let dir = tempdir().unwrap();
    let (exe_path, mod_dir, mut cfg) = setup_fake_game_layout(dir.path());
    cfg.enable_dummy_bypass = true;
    cfg.auto_adopt_new_workshop_downloads = true;

    let vanilla_pak = mod_dir.join("pak01_dir.vpk");
    fs::write(&vanilla_pak, b"VANILLA").unwrap();

    let ws_vpk = Path::new(&cfg.workshop_dir).join("998877.vpk");
    write_custom_vpk(&ws_vpk, "Auto Adopted Mod", None, true, false, false);

    let hook = Arc::new(MockGameHookBridge::new());
    hook.set_hold_real_os_locks(true);
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 9345,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });
    hook.mount_and_lock_vpks(&[
        ws_vpk.to_string_lossy().into_owned(),
        vanilla_pak.to_string_lossy().into_owned(),
    ]);

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg.clone(), hook.clone(), events);
    let snap = engine.scan().unwrap();
    assert!(snap.open_issues.is_empty());

    let adopted = snap
        .addons
        .iter()
        .find(|a| a.workshop_id == Some(WorkshopId(998877)))
        .expect("adopted addon present");
    let adopted_path = adopted.current_path.as_deref().expect("loading path");
    assert!(adopted_path.contains(&cfg.loading_dir));

    let mounted = hook.snapshot().mounted_vpks;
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
    let dir = tempdir().unwrap();
    let (exe_path, _mod_dir, mut cfg) = setup_fake_game_layout(dir.path());
    // Default AppConfig must have Hotplug master switch disabled (`enable_hotplug == false`)
    assert!(!AppConfig::default().enable_hotplug);
    assert!(AppConfig::default().inherit_steam_launch_args);
    assert!(AppConfig::default().game_launch_args.is_empty());
    cfg.enable_hotplug = false;

    let addons_dir = std::path::PathBuf::from(&cfg.loading_dir);
    let startup_vpk = addons_dir.join("startup_enabled.vpk");
    let later_disabled = addons_dir.join("later_enabled.vpk.disabled");
    write_custom_vpk(&startup_vpk, "Startup Enabled", None, true, false, false);
    write_custom_vpk(&later_disabled, "Later Enabled", None, false, true, false);

    let fake_steam_exe = dir.path().join("steam.exe");
    fs::write(&fake_steam_exe, b"MZ_FAKE_STEAM").unwrap();

    let hook = Arc::new(MockGameHookBridge::new());
    hook.set_steam_exe(Some(fake_steam_exe.clone()));
    hook.set_steam_launch_options(Some("-novid -insecure".into()));

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg.clone(), hook.clone(), events);
    let snap = engine.scan().unwrap();

    let startup_id = snap
        .addons
        .iter()
        .find(|a| a.title == "Startup Enabled")
        .unwrap()
        .id
        .clone();
    let later_id = snap
        .addons
        .iter()
        .find(|a| a.title == "Later Enabled")
        .unwrap()
        .id
        .clone();

    // 1. Master switch OFF: Launch Game still works via Steam (-applaunch 550) and inherits Steam launch args,
    //    without attaching Hotplug or exposing can_attach_hook.
    let launch_res = engine
        .launch_game(LaunchGameRequest::default())
        .await
        .unwrap();
    assert_eq!(launch_res.state, GameInstanceState::Launching);
    assert!(hook.calls().iter().any(|c| matches!(
        c,
        MockHookCall::LaunchViaSteam { extra_args, .. } if extra_args.is_empty()
    )));

    let unhooked_status = engine.get_game_instance_status();
    assert_eq!(
        unhooked_status.state,
        GameInstanceState::RunningInsecureUnattached
    );
    assert!(!unhooked_status.hook_attached);
    assert!(!unhooked_status.can_attach_hook);
    assert!(matches!(
        engine.attach_game_hook().await,
        Err(CoreError::Unsupported(msg)) if msg == "game.errors.hotplugDisabled"
    ));

    // 2. Unhooked game blocks disabling startup-enabled VPK, allows enabling a disabled VPK,
    //    and allows disabling that newly enabled VPK again before restarting.
    let err_disable_startup = engine
        .toggle_addons(std::slice::from_ref(&startup_id), false, false)
        .unwrap_err();
    assert!(
        matches!(err_disable_startup, CoreError::Conflict(msg) if msg == "game.errors.unhookedStartupVpkLocked")
    );
    assert!(startup_vpk.is_file());

    engine
        .toggle_addons(std::slice::from_ref(&later_id), true, false)
        .unwrap();
    assert!(addons_dir.join("later_enabled.vpk").is_file());

    engine
        .toggle_addons(std::slice::from_ref(&later_id), false, false)
        .unwrap();
    assert!(addons_dir.join("later_enabled.vpk.disabled").is_file());

    // 3. Turning master switch ON attaches Hook; simulating a map-loading stall preserves HookReady (LoadingMap).
    let mut cfg_hotplug_on = cfg;
    cfg_hotplug_on.enable_hotplug = true;
    engine.save_config(cfg_hotplug_on).unwrap();
    let hooked_status = engine.get_game_instance_status();
    assert_eq!(hooked_status.state, GameInstanceState::HookReady);
    assert!(hooked_status.hook_attached);

    hook.set_simulate_map_load_stall(true);
    let stalled_status = engine.get_game_instance_status();
    assert_eq!(
        stalled_status.state,
        GameInstanceState::HookReady,
        "hooked instance must tolerate map-loading main-thread stalls without dropping into Error"
    );
    assert_eq!(stalled_status.phase, GameSessionPhase::LoadingMap);

    hook.set_simulate_map_load_stall(false);
    hook.set_in_game_map(true, true, "c1m1_hotel");
    let recovered_status = engine.get_game_instance_status();
    assert_eq!(recovered_status.state, GameInstanceState::HookReady);
    assert_eq!(recovered_status.phase, GameSessionPhase::InGame);
    assert_eq!(recovered_status.current_map.as_deref(), Some("c1m1_hotel"));
    let _ = exe_path;
}

#[tokio::test]
async fn unhooked_game_allows_reconcile_ignore_and_toggle_with_dummy_while_blocking_startup_dummy_deletion(
) {
    let dir = tempdir().unwrap();
    let (exe_path, _mod_dir, mut cfg) = setup_fake_game_layout(dir.path());
    cfg.enable_hotplug = false;
    cfg.enable_dummy_bypass = true;
    cfg.game_update_dummy_policy = l4a_protocol::GameUpdateDummyPolicy::Ask;

    let addons_dir = std::path::PathBuf::from(&cfg.loading_dir);
    let workshop_dir = std::path::PathBuf::from(&cfg.workshop_dir);

    // 1. Enabled loading/ addon with a startup-enabled Dummy V2 in workshop/
    let enabled_vpk = addons_dir.join("555111_enabled.vpk");
    write_custom_vpk(&enabled_vpk, "Enabled With Dummy", None, true, false, false);
    let enabled_hash = l4a_vpk::extract_addon_metadata(&enabled_vpk, dir.path()).content_hash;
    let enabled_size = fs::metadata(&enabled_vpk).unwrap().len();
    generate_dummy_vpk(
        &enabled_vpk,
        workshop_dir.join("555111.vpk"),
        &DummySpec {
            workshop_id: WorkshopId(555111),
            original_hash: enabled_hash,
            original_size: enabled_size,
            original_time_updated: None,
        },
    )
    .unwrap();

    // 2. Disabled loading/ addon that ALSO has a startup-enabled Dummy V2 in workshop/
    let disabled_vpk = addons_dir.join("555222_disabled.vpk.disabled");
    write_custom_vpk(
        &disabled_vpk,
        "Disabled With Dummy",
        None,
        false,
        true,
        false,
    );
    let disabled_hash = l4a_vpk::extract_addon_metadata(&disabled_vpk, dir.path()).content_hash;
    let disabled_size = fs::metadata(&disabled_vpk).unwrap().len();
    generate_dummy_vpk(
        &disabled_vpk,
        workshop_dir.join("555222.vpk"),
        &DummySpec {
            workshop_id: WorkshopId(555222),
            original_hash: disabled_hash,
            original_size: disabled_size,
            original_time_updated: None,
        },
    )
    .unwrap();

    let hook = Arc::new(MockGameHookBridge::new());
    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg, hook.clone(), events);
    let snap = engine.scan().unwrap();

    let disabled_id = snap
        .addons
        .iter()
        .find(|a| a.workshop_id == Some(WorkshopId(555222)))
        .unwrap()
        .id
        .clone();

    // Start unhooked game so both `555111_enabled.vpk`, `workshop/555111.vpk`, and `workshop/555222.vpk` are locked
    hook.set_process(DiscoveredGameProcess::SecuredInstance {
        pid: 9333,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
    });
    let status = engine.get_game_instance_status();
    assert_eq!(status.state, GameInstanceState::RunningSecured);

    // Enabling and re-disabling `555222` in loading/ must succeed because it only renames `loading/555222_disabled.vpk*`,
    // never mutating `workshop/555222.vpk`!
    engine
        .toggle_addons(std::slice::from_ref(&disabled_id), true, false)
        .unwrap();
    assert!(addons_dir.join("555222_disabled.vpk").is_file());
    engine
        .toggle_addons(std::slice::from_ref(&disabled_id), false, false)
        .unwrap();
    assert!(addons_dir.join("555222_disabled.vpk.disabled").is_file());

    // Deleting `555222` from disk must be blocked while unhooked because `workshop/555222.vpk` was enabled at startup!
    let del_err = engine
        .delete_addons(std::slice::from_ref(&disabled_id), true, false)
        .unwrap_err();
    assert!(
        matches!(del_err, CoreError::Conflict(msg) if msg == "game.errors.unhookedStartupVpkLocked")
    );
    assert!(workshop_dir.join("555222.vpk").is_file());

    // Overwrite `workshop/555111.vpk` with a real VPK to trigger a DummyOverwritten reconcile issue
    write_custom_vpk(
        &workshop_dir.join("555111.vpk"),
        "Enabled With Dummy v2",
        None,
        true,
        true,
        false,
    );
    let snap_with_issue = engine.scan().unwrap();
    assert_eq!(snap_with_issue.open_issues.len(), 1);
    let issue_id = snap_with_issue.open_issues[0].id.clone();

    // Mutating reconcile action (`AdoptWorkshopUpdate`) must be blocked while unhooked
    let adopt_err = engine
        .resolve_issue(&issue_id, ReconcileAction::AdoptWorkshopUpdate)
        .unwrap_err();
    assert!(
        matches!(adopt_err, CoreError::Conflict(msg) if msg == "game.errors.unhookedStartupVpkLocked")
    );

    // DB-only `Ignore` action must succeed while unhooked!
    let after_ignore = engine
        .resolve_issue(&issue_id, ReconcileAction::Ignore)
        .unwrap();
    assert!(after_ignore.open_issues.is_empty());
}

#[test]
fn in_game_hotplug_syncs_addonlist_with_single_backslash_and_preserves_unpacked_dirs() {
    let dir = tempdir().unwrap();
    let (exe_path, mod_dir, mut cfg) = setup_fake_game_layout(dir.path());
    cfg.enable_dummy_bypass = false;

    let addons_dir = std::path::PathBuf::from(&cfg.loading_dir);
    let workshop_dir = std::path::PathBuf::from(&cfg.workshop_dir);

    let ws_vpk = workshop_dir.join("3732190680.vpk");
    let hot_skin_disabled = addons_dir.join("hot_skin.vpk.disabled");
    write_custom_vpk(&ws_vpk, "Workshop Rifle", None, true, false, false);
    write_custom_vpk(&hot_skin_disabled, "Hot Skin", None, true, false, false);

    // Pre-seed addonlist.txt with a stale "0" workshop entry and a disabled unpacked addon folder
    let addonlist_path = mod_dir.join("addonlist.txt");
    fs::write(
        &addonlist_path,
        "\"AddonList\"\n{\n\t\"workshop\\3732190680.vpk\"\t\t\"0\"\n\t\"my_unpacked_addon\"\t\t\"0\"\n\t\"hot_skin.vpk\"\t\t\"0\"\n}\n",
    )
    .unwrap();

    let vanilla_pak = mod_dir.join("pak01_dir.vpk");
    fs::write(&vanilla_pak, b"VANILLA").unwrap();

    let hook = Arc::new(MockGameHookBridge::new());
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 9444,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });
    hook.set_in_game_map(true, true, "c1m1_hotel");
    hook.mount_and_lock_vpks(&[
        ws_vpk.to_string_lossy().into_owned(),
        vanilla_pak.to_string_lossy().into_owned(),
    ]);

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg, hook, events);
    let snap = engine.scan().unwrap();

    let hot_skin_id = snap
        .addons
        .iter()
        .find(|a| a.title == "Hot Skin")
        .unwrap()
        .id
        .clone();

    // Toggle addon ON while actively in-game (`is_connected = true`)
    engine
        .toggle_addons(std::slice::from_ref(&hot_skin_id), true, false)
        .unwrap();

    // `addonlist.txt` must already be updated on disk during the active match using single-backslash format
    let raw = fs::read_to_string(&addonlist_path).unwrap();
    assert!(
        raw.contains("\"workshop\\3732190680.vpk\""),
        "addonlist.txt must write single backslash for workshop entries: {raw}"
    );
    assert!(
        !raw.contains("workshop\\\\3732190680.vpk"),
        "addonlist.txt must not double-escape backslashes: {raw}"
    );

    let parsed = AddonListFile::parse(&raw);
    let map: std::collections::HashMap<_, _> = parsed.entries.into_iter().collect();
    assert_eq!(map.get("workshop\\3732190680.vpk"), Some(&true));
    assert_eq!(map.get("hot_skin.vpk"), Some(&true));
    assert_eq!(
        map.get("my_unpacked_addon"),
        Some(&false),
        "disabled unpacked addon directory must retain its \"0\" state"
    );
}

#[test]
fn game_monitor_with_explicit_handle_emits_live_status_changes_from_non_tokio_setup_thread() {
    let dir = tempdir().unwrap();
    let (exe_path, _mod_dir, cfg) = setup_fake_game_layout(dir.path());
    let exe_str = exe_path.to_string_lossy().into_owned();

    let hook = Arc::new(MockGameHookBridge::new());
    let events = Arc::new(RecordedEvents::default());
    let engine = Arc::new(make_engine_with_hook(
        dir.path(),
        cfg,
        hook.clone(),
        events.clone(),
    ));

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
            for ev in events.drain() {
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

    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 7777,
        exe_path: Some(exe_str.clone()),
        engine_ready: false,
    });
    let waiting = wait_for_status(&|s| s.state == GameInstanceState::WaitingForEngine);
    assert_eq!(waiting.pid, Some(7777));

    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 7777,
        exe_path: Some(exe_str),
        engine_ready: true,
    });
    let hooked = wait_for_status(&|s| {
        s.state == GameInstanceState::HookReady && s.phase == GameSessionPhase::MainMenu
    });
    assert!(hooked.hook_attached);

    hook.set_in_game_map(true, true, "c2m1_highway");
    let in_game = wait_for_status(&|s| {
        s.state == GameInstanceState::HookReady
            && s.phase == GameSessionPhase::InGame
            && s.current_map.as_deref() == Some("c2m1_highway")
    });
    assert_eq!(in_game.current_map.as_deref(), Some("c2m1_highway"));

    hook.set_process(DiscoveredGameProcess::NotRunning);
    let stopped = wait_for_status(&|s| s.state == GameInstanceState::Stopped);
    assert!(!stopped.hook_attached);

    rt.block_on(engine.shutdown());
}

#[test]
fn disabling_addon_with_cjk_vpk_and_missing_or_disabled_addonlist_never_panics_or_flips_zero_flags()
{
    let dir = tempdir().unwrap();
    let (exe_path, mod_dir, mut cfg) = setup_fake_game_layout(dir.path());
    cfg.enable_hotplug = false;
    let addons_dir = std::path::PathBuf::from(&cfg.loading_dir);

    // 1. `addonlist.txt` does NOT exist yet, and `addons/` contains `求生之路.vpk` + `target_mod.vpk`:
    //    disabling `target_mod.vpk` with hotplug OFF must never panic on UTF-8 char boundaries!
    let cjk_vpk = addons_dir.join("求生之路.vpk");
    let target_vpk = addons_dir.join("target_mod.vpk");
    let in_game_disabled_vpk = addons_dir.join("player_unchecked.vpk");
    write_custom_vpk(&cjk_vpk, "Left 4 Dead CN", None, true, false, false);
    write_custom_vpk(&target_vpk, "Target Mod", None, true, false, false);
    write_custom_vpk(
        &in_game_disabled_vpk,
        "Player Unchecked In Game",
        None,
        true,
        false,
        false,
    );

    let addonlist_path = mod_dir.join("addonlist.txt");
    fs::remove_file(&addonlist_path).unwrap();
    assert!(!addonlist_path.exists());

    let hook = Arc::new(MockGameHookBridge::new());
    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg.clone(), hook.clone(), events);
    let snap = engine.scan().unwrap();

    let target_id = snap
        .addons
        .iter()
        .find(|a| a.title == "Target Mod")
        .unwrap()
        .id
        .clone();
    let cjk_id = snap
        .addons
        .iter()
        .find(|a| a.title == "Left 4 Dead CN")
        .unwrap()
        .id
        .clone();

    engine
        .toggle_addons(std::slice::from_ref(&target_id), false, false)
        .unwrap();
    assert!(addons_dir.join("target_mod.vpk.disabled").is_file());
    assert!(
        !addonlist_path.exists(),
        "disabling an addon with hotplug OFF must not create or rewrite addonlist.txt"
    );

    // 2. Seed `addonlist.txt` where the player unchecked `player_unchecked.vpk` (`"0"`) inside L4D2.
    //    Disabling/enabling `target_mod.vpk` with hotplug OFF must NOT touch `addonlist.txt`.
    let initial_addonlist =
        "\"AddonList\"\n{\n\t\"求生之路.vpk\"\t\t\"1\"\n\t\"player_unchecked.vpk\"\t\t\"0\"\n}\n";
    fs::write(&addonlist_path, initial_addonlist).unwrap();

    engine
        .toggle_addons(std::slice::from_ref(&target_id), true, false)
        .unwrap();
    engine
        .toggle_addons(std::slice::from_ref(&target_id), false, false)
        .unwrap();
    assert_eq!(
        fs::read_to_string(&addonlist_path).unwrap(),
        initial_addonlist,
        "addonlist.txt must remain completely untouched when enable_hotplug is false"
    );

    // 3. Turn hotplug ON with an attached `-insecure` game where `player_unchecked.vpk` is NOT mounted:
    //    disabling `求生之路.vpk` removes `求生之路.vpk` while preserving `"player_unchecked.vpk" "0"`!
    let mut cfg_on = cfg;
    cfg_on.enable_hotplug = true;
    engine.save_config(cfg_on).unwrap();
    let vanilla_pak = mod_dir.join("pak01_dir.vpk");
    fs::write(&vanilla_pak, b"VANILLA").unwrap();
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 9666,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });
    hook.mount_and_lock_vpks(&[
        cjk_vpk.to_string_lossy().into_owned(),
        vanilla_pak.to_string_lossy().into_owned(),
    ]);

    engine
        .toggle_addons(std::slice::from_ref(&cjk_id), false, false)
        .unwrap();
    let parsed = AddonListFile::parse(&fs::read_to_string(&addonlist_path).unwrap());
    assert_eq!(
        parsed.entries,
        vec![("player_unchecked.vpk".to_string(), false)],
        "hotplug addonlist sync must preserve \"0\" on untouched VPKs disabled by the player in-game"
    );
}

#[tokio::test]
async fn hotplug_rolls_back_failed_batches_defers_campaigns_during_map_load_and_guards_companion_vpks(
) {
    use l4a_vpk::{write_vpk, VpkFileToWrite};

    let dir = tempdir().unwrap();
    let (exe_path, mod_dir, cfg) = setup_fake_game_layout(dir.path());
    let addons_dir = std::path::PathBuf::from(&cfg.loading_dir);
    let vanilla_pak = mod_dir.join("pak01_dir.vpk");
    fs::write(&vanilla_pak, b"VANILLA").unwrap();

    // 1. Multi-part custom campaign (`lb_m1`) + companion asset pack sharing identical `addoninfo.txt` CRC,
    //    plus a Mutation mode pack that lists official `c1m1_hotel` in `missions/*.txt` without any `.bsp`,
    //    plus two normal skins for conflict-rollback testing, plus a disabled foreign campaign (`yichang01`).
    let shared_addoninfo =
        b"\"AddonInfo\"\n{\n  \"addontitle\" \"Last Breath\"\n  \"addonauthor\" \"jaiz\"\n}\n"
            .to_vec();
    let lb_main = addons_dir.join("lb_part1.vpk");
    write_vpk(
        &lb_main,
        &[
            VpkFileToWrite {
                ext: "txt".into(),
                path: "".into(),
                filename: "addoninfo".into(),
                content: shared_addoninfo.clone(),
            },
            VpkFileToWrite {
                ext: "txt".into(),
                path: "missions".into(),
                filename: "lb".into(),
                content: b"\"mission\"\n{\n  \"Name\" \"LastBreath\"\n  \"modes\" { \"coop\" { \"1\" { \"Map\" \"lb_m1\" } } }\n}\n".to_vec(),
            },
        ],
    )
    .unwrap();
    let lb_companion = addons_dir.join("lb_assets.vpk");
    write_vpk(
        &lb_companion,
        &[
            VpkFileToWrite {
                ext: "txt".into(),
                path: "".into(),
                filename: "addoninfo".into(),
                content: shared_addoninfo,
            },
            VpkFileToWrite {
                ext: "mdl".into(),
                path: "models/props".into(),
                filename: "lb_tree".into(),
                content: b"IDST0_TREE".to_vec(),
            },
        ],
    )
    .unwrap();

    let mutation_on_official = addons_dir.join("mutation_official.vpk");
    write_vpk(
        &mutation_on_official,
        &[
            VpkFileToWrite {
                ext: "txt".into(),
                path: "".into(),
                filename: "addoninfo".into(),
                content: b"\"AddonInfo\"\n{\n  \"addontitle\" \"Official Map Mutation\"\n}\n"
                    .to_vec(),
            },
            VpkFileToWrite {
                ext: "txt".into(),
                path: "modes".into(),
                filename: "mymut".into(),
                content: b"\"mymut\"\n{\n  \"base\" \"coop\"\n}\n".to_vec(),
            },
            VpkFileToWrite {
                ext: "txt".into(),
                path: "missions".into(),
                filename: "campaign1_mut".into(),
                content: b"\"mission\"\n{\n  \"Name\" \"L4D2C1\"\n  \"modes\" { \"mymut\" { \"1\" { \"Map\" \"c1m1_hotel\" } } }\n}\n".to_vec(),
            },
        ],
    )
    .unwrap();

    let skin_a = addons_dir.join("skin_a.vpk");
    let skin_b = addons_dir.join("skin_b.vpk");
    let foreign_camp_disabled = addons_dir.join("foreign_yichang.vpk.disabled");
    write_custom_vpk(&skin_a, "Skin A", None, true, false, true);
    write_custom_vpk(&skin_b, "Skin B", None, true, false, true);
    write_custom_vpk(
        &foreign_camp_disabled,
        "Foreign Yichang",
        Some("yichang01"),
        true,
        false,
        true,
    );

    let hook = Arc::new(MockGameHookBridge::new());
    hook.set_hold_real_os_locks(true);
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 9777,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_hook(dir.path(), cfg, hook.clone(), events.clone());
    let snap = engine.scan().unwrap();
    let find_id = |title: &str| {
        snap.addons
            .iter()
            .find(|a| a.title == title)
            .unwrap_or_else(|| panic!("missing addon {title}"))
            .id
            .clone()
    };
    let skin_a_id = find_id("Skin A");
    let mut_id = find_id("Official Map Mutation");
    let foreign_id = find_id("Foreign Yichang");
    let lb_companion_id = snap
        .addons
        .iter()
        .find(|a| a.current_file_name.as_deref() == Some("lb_assets.vpk"))
        .unwrap()
        .id
        .clone();

    // A) Failed rename conflict (`skin_a.vpk` -> `skin_b.vpk` already occupied) MUST roll back
    //    without emitting `AddonHotplugApplied` or flushing models!
    hook.set_in_game_map(true, true, "c1m1_hotel");
    hook.mount_and_lock_vpks(&[
        skin_a.to_string_lossy().into_owned(),
        skin_b.to_string_lossy().into_owned(),
        mutation_on_official.to_string_lossy().into_owned(),
        vanilla_pak.to_string_lossy().into_owned(),
    ]);
    events.drain();
    hook.clear_calls();
    let conflict_report = engine
        .apply_renames(&[(skin_a_id, "skin_b.vpk".to_string())])
        .unwrap();
    assert!(conflict_report
        .items
        .iter()
        .all(|i| i.outcome != l4a_protocol::AddonOperationOutcome::Applied));
    assert!(
        !events
            .drain()
            .iter()
            .any(|ev| matches!(ev, CoreEvent::AddonHotplugApplied { .. })),
        "failed batch must roll back instead of emitting AddonHotplugApplied"
    );
    assert!(
        hook.snapshot()
            .mounted_vpks
            .iter()
            .any(|p| p.ends_with("skin_a.vpk")),
        "pre-unmounted skin_a.vpk must be restored after failed rename batch"
    );

    // B) Disabling a Mutation pack that lists official `c1m1_hotel` while playing `c1m1_hotel` MUST succeed!
    engine
        .toggle_addons(std::slice::from_ref(&mut_id), false, false)
        .unwrap();
    assert!(addons_dir.join("mutation_official.vpk.disabled").is_file());

    // C) During LoadingMap (`is_connected = true`, `level_name_short = ""`), enabling a foreign campaign
    //    MUST defer mounting instead of hoisting it ahead of `pak01_dir.vpk`!
    hook.set_in_game_map(true, false, "");
    engine
        .toggle_addons(std::slice::from_ref(&foreign_id), true, false)
        .unwrap();
    assert!(
        !hook
            .snapshot()
            .mounted_vpks
            .iter()
            .any(|p| p.ends_with("foreign_yichang.vpk")),
        "foreign campaign must not be force-mounted at HEAD while map name is empty during LoadingMap"
    );

    // D) While playing custom map `lb_m1`, disabling the companion asset VPK (`lb_assets.vpk`) MUST be blocked,
    //    and manual `sync_game_hotplug` must also refuse to unmount an externally disabled active campaign VPK!
    hook.set_in_game_map(true, true, "lb_m1");
    hook.mount_and_lock_vpks(&[
        lb_main.to_string_lossy().into_owned(),
        lb_companion.to_string_lossy().into_owned(),
        vanilla_pak.to_string_lossy().into_owned(),
    ]);
    let companion_err = engine
        .toggle_addons(std::slice::from_ref(&lb_companion_id), false, false)
        .unwrap_err();
    assert!(
        matches!(companion_err, CoreError::Conflict(ref msg) if msg.contains("lb_m1")),
        "companion VPK of active custom map must be protected: {companion_err:?}"
    );
}
