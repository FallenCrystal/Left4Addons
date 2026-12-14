use super::addonlist::{reconcile_addonlist, write_addonlist};
use super::hotplug_tx::{DeferredLiveHotplug, VpkRestore};
use super::load_order::compute_reordered_vpks;
use super::{ADDONLIST_SYNC_FAILED, HOOK_TIMEOUT, HOTPLUG_SYNC_QUEUED};
use crate::engine::L4aEngine;
use crate::error::CoreError;
use crate::game::mock::MockGameHookBridge;
use crate::game::{DiscoveredGameProcess, GameHookBridge};
use l4a_protocol::{
    AppConfig, CoreEvent, GameInstanceState, GameInstanceStatus, HotplugReloadHints,
};
use l4a_vpk::AddonListFile;
use std::collections::VecDeque;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[test]
fn addonlist_transaction_preserves_a_checkbox_saved_after_planning() {
    let root = tempfile::tempdir().unwrap();
    let addons_dir = root.path().join("addons");
    let addonlist = root.path().join("addonlist.txt");
    std::fs::create_dir(&addons_dir).unwrap();
    let cfg = AppConfig {
        loading_dir: addons_dir.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let disk = vec![addons_dir.join("skin.vpk").to_string_lossy().into_owned()];
    let mut desired = disk.clone();
    let first = reconcile_addonlist(&cfg, &disk, &[], &mut desired, false, None).unwrap();
    write_addonlist(first).unwrap();

    let plan = reconcile_addonlist(&cfg, &disk, &[], &mut desired, false, None).unwrap();
    assert_eq!(desired, disk);
    let saved_by_game = "\"AddonList\"\n{\n\t\"skin.vpk\" \"0\"\n}\n";
    std::fs::write(&addonlist, saved_by_game).unwrap();

    assert!(write_addonlist(plan).is_err());
    assert_eq!(std::fs::read_to_string(&addonlist).unwrap(), saved_by_game);

    let next = reconcile_addonlist(&cfg, &disk, &[], &mut desired, false, None).unwrap();
    assert!(desired.is_empty());
    write_addonlist(next).unwrap();
    assert_eq!(
        AddonListFile::read(&addonlist).unwrap().entries,
        vec![("skin.vpk".into(), false)]
    );
}

#[derive(Default)]
struct TestEvents(Mutex<Vec<CoreEvent>>);

impl TestEvents {
    fn drain(&self) -> Vec<CoreEvent> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

impl crate::EventSink for TestEvents {
    fn emit(&self, event: CoreEvent) {
        self.0.lock().unwrap().push(event);
    }
}

fn make_unit_engine(
    root: &Path,
    cfg: AppConfig,
    hook: Arc<dyn GameHookBridge>,
    events: Arc<TestEvents>,
) -> L4aEngine {
    let paths = crate::AppPaths::from_runtime_dir(root.join("runtime"));
    let db = Arc::new(crate::db::LocalDb::open(&paths.db_path).unwrap());
    let mirror = Arc::new(crate::mirror::MirrorRouter::empty());
    let steam = Arc::new(crate::steam::MockSteamBridge::new(false));
    let resolver = Arc::new(crate::workshop::WorkshopResolver::new(
        vec![Arc::new(crate::workshop::SteamBridgeProvider::new(
            steam.clone(),
        ))],
        crate::workshop::SourceRoutingPolicy::default(),
    ));
    L4aEngine::with_dependencies_and_game_hook(
        paths, db, cfg, mirror, steam, resolver, hook, events,
    )
    .unwrap()
}

struct HotplugTestEnv {
    _dir: tempfile::TempDir,
    mod_dir: std::path::PathBuf,
    vpk_path: std::path::PathBuf,
    cfg: AppConfig,
    bridge: Arc<MockGameHookBridge>,
    events: Arc<TestEvents>,
    engine: L4aEngine,
}

fn setup_hotplug_test_env(
    pid: u32,
    vpk_rel: &str,
    addon_title: &str,
    addonlist_bytes: &[u8],
) -> HotplugTestEnv {
    let dir = tempfile::tempdir().unwrap();
    let game_root = dir.path().join("Left 4 Dead 2");
    let mod_dir = game_root.join("left4dead2");
    let addons = mod_dir.join("addons");
    let workshop = addons.join("workshop");
    std::fs::create_dir_all(&workshop).unwrap();
    let exe_path = game_root.join("left4dead2.exe");
    let pak01_path = mod_dir.join("pak01_dir.vpk");
    std::fs::write(&exe_path, b"MZ").unwrap();
    std::fs::write(&pak01_path, b"PAK01").unwrap();
    std::fs::write(mod_dir.join("addonlist.txt"), addonlist_bytes).unwrap();
    let vpk_path = addons.join(vpk_rel);
    l4a_vpk::write_vpk(
        &vpk_path,
        &[l4a_vpk::VpkFileToWrite {
            ext: "txt".into(),
            path: "".into(),
            filename: "addoninfo".into(),
            content: format!(r#""AddonInfo" {{ "addontitle" "{addon_title}" }}"#).into_bytes(),
        }],
    )
    .unwrap();
    let cfg = AppConfig {
        loading_dir: addons.to_string_lossy().into_owned(),
        workshop_dir: workshop.to_string_lossy().into_owned(),
        enable_hotplug: true,
        enable_live_hotplug: true,
        ..Default::default()
    };
    let bridge = Arc::new(MockGameHookBridge::new());
    bridge.set_process(DiscoveredGameProcess::InsecureInstance {
        pid,
        exe_path: Some(exe_path.to_string_lossy().into_owned()),
        engine_ready: true,
    });
    bridge.set_mod_dir(mod_dir.to_string_lossy().into_owned());
    bridge.mount_tail_and_lock_vpks(&[pak01_path.to_string_lossy().into_owned()]);
    bridge.ensure_attached(pid).unwrap();
    let events = Arc::new(TestEvents::default());
    let engine = make_unit_engine(dir.path(), cfg.clone(), bridge.clone(), events.clone());
    HotplugTestEnv {
        _dir: dir,
        mod_dir,
        vpk_path,
        cfg,
        bridge,
        events,
        engine,
    }
}

fn hook_ready_status(pid: u32) -> GameInstanceStatus {
    GameInstanceStatus {
        state: GameInstanceState::HookReady,
        pid: Some(pid),
        ..Default::default()
    }
}

#[test]
fn c2_transient_apply_failure_queues_deferred_sync_and_recovers_on_retry() {
    let pid = 4242;
    let env = setup_hotplug_test_env(
        pid,
        "skin.vpk.disabled",
        "Deferred Skin",
        b"\"AddonList\"\n{\n}\n",
    );
    env.bridge
        .push_apply_error(CoreError::Conflict(HOOK_TIMEOUT.into()));

    let snap = env.engine.scan().unwrap();
    let skin_id = snap
        .addons
        .iter()
        .find(|a| a.title == "Deferred Skin")
        .unwrap()
        .id
        .clone();

    env.engine
        .toggle_addons(std::slice::from_ref(&skin_id), true, false)
        .unwrap();
    assert!(env.engine.deferred_hotplug.lock().unwrap().is_some());
    assert!(env.events.drain().iter().any(|ev| matches!(
        ev,
        CoreEvent::AddonHotplugApplied { report }
            if report.warnings.iter().any(|w| w == HOTPLUG_SYNC_QUEUED)
    )));

    env.engine.retry_deferred_hotplug(&hook_ready_status(pid));
    assert!(env.engine.deferred_hotplug.lock().unwrap().is_none());
    assert!(env.bridge.take_apply_call_count() >= 2);
}

#[test]
fn c3_non_utf8_addonlist_pauses_retry_until_changed_and_transient_error_retains_restore() {
    let pid = 5151;
    let env = setup_hotplug_test_env(pid, "skin.vpk", "Recoverable Skin", b"\xff\xfe");
    let addonlist_path = env.mod_dir.join("addonlist.txt");
    let skin_str = env.vpk_path.to_string_lossy().into_owned();
    let ready_status = hook_ready_status(pid);

    // Part A: `sync_hints` hitting non-UTF8 `addonlist.txt` pauses on `(len, mtime)` with 0 apply calls.
    env.engine.defer_hotplug(
        &env.cfg,
        Some(DeferredLiveHotplug::sync(
            pid,
            HotplugReloadHints {
                has_materials: true,
                ..Default::default()
            },
        )),
        None,
    );

    // 1st retry hits non-UTF8 `addonlist.txt`: pauses on `(len, mtime)` and emits 1 warning.
    env.engine.retry_deferred_hotplug(&ready_status);
    assert_eq!(env.bridge.take_apply_call_count(), 0);
    assert!(env.events.drain().iter().any(|ev| matches!(
        ev,
        CoreEvent::AddonHotplugApplied { report }
            if report.warnings.iter().any(|w| w == ADDONLIST_SYNC_FAILED)
    )));

    // 2nd immediate retry sees unchanged invalid `addonlist.txt` and short-circuits cleanly.
    env.engine.retry_deferred_hotplug(&ready_status);
    assert!(env.events.drain().is_empty());

    // Fix `addonlist.txt` with valid UTF-8 -> queued sync unpauses and converges.
    std::fs::write(
        &addonlist_path,
        "\"AddonList\"\n{\n\t\"skin.vpk\" \"1\"\n}\n",
    )
    .unwrap();
    env.engine.retry_deferred_hotplug(&ready_status);
    assert_eq!(env.bridge.take_apply_call_count(), 1);
    assert!(env.engine.deferred_hotplug.lock().unwrap().is_none());

    // Part B: transient `TimedOut` failure on `restore_vpks` retains `VpkRestore` with backoff.
    let mut restores = VecDeque::new();
    restores.push_back(VpkRestore {
        paths: vec![skin_str.clone()],
        previous_head: Vec::new(),
        previous_desired: vec![skin_str.clone()],
        previous_enabled: vec![skin_str],
    });
    env.engine.defer_hotplug(
        &env.cfg,
        Some(DeferredLiveHotplug {
            pid,
            sync_hints: None,
            restores,
        }),
        None,
    );
    env.bridge.push_apply_error(CoreError::Io(io::Error::new(
        io::ErrorKind::TimedOut,
        "pipe timeout",
    )));
    env.engine.retry_deferred_hotplug(&ready_status);
    assert_eq!(env.bridge.take_apply_call_count(), 1);
    {
        let guard = env.engine.deferred_hotplug.lock().unwrap();
        let pending = guard
            .as_ref()
            .expect("restore must remain queued on TimedOut");
        assert_eq!(pending.live.as_ref().unwrap().restores.len(), 1);
        assert!(pending.next_retry_at.is_some());
        assert_eq!(pending.backoff_secs, 2);
    }

    // Clear backoff deadline and confirm restore converges on the subsequent retry.
    env.engine
        .deferred_hotplug
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .next_retry_at = None;
    env.engine.retry_deferred_hotplug(&ready_status);
    assert_eq!(env.bridge.take_apply_call_count(), 1);
    assert!(env.engine.deferred_hotplug.lock().unwrap().is_none());
}

#[test]
fn compute_reordered_vpks_handles_junction_aliases_and_preserves_order() {
    // 1. Case-insensitive, mixed-slash, and verbatim `\\?\` prefix normalization
    let win_cfg = AppConfig {
        loading_dir: r"C:\Games\L4D2\left4dead2\addons".into(),
        workshop_dir: r"C:\Games\L4D2\left4dead2\addons\workshop".into(),
        ..AppConfig::default()
    };
    let before_norm = vec![
        r"C:/Games/L4D2/left4dead2/addons/A.VPK".to_string(),
        r"\\?\c:\games\l4d2\left4dead2\addons\b.vpk".to_string(),
        r"C:\Games\L4D2\left4dead2\addons\c.vpk".to_string(),
    ];
    let after_same_norm = vec![
        r"c:\games\l4d2\left4dead2\addons\a.vpk".to_string(),
        r"C:\Games\L4D2\left4dead2\addons\B.vpk".to_string(),
        r"C:\Games\L4D2\left4dead2\addons\c.vpk".to_string(),
    ];
    assert!(compute_reordered_vpks(
        &before_norm,
        &after_same_norm,
        &win_cfg,
        r"C:\Games\L4D2\left4dead2",
    )
    .is_empty());

    let after_swap_norm = vec![
        r"C:\Games\L4D2\left4dead2\addons\B.vpk".to_string(),
        r"c:\games\l4d2\left4dead2\addons\a.vpk".to_string(),
        r"C:\Games\L4D2\left4dead2\addons\c.vpk".to_string(),
    ];
    assert_eq!(
        compute_reordered_vpks(
            &before_norm,
            &after_swap_norm,
            &win_cfg,
            r"C:\Games\L4D2\left4dead2",
        ),
        vec![
            r"C:\Games\L4D2\left4dead2\addons\B.vpk".to_string(),
            r"c:\games\l4d2\left4dead2\addons\a.vpk".to_string(),
        ]
    );

    // 2. Real symlink/junction alias between `mod_dir/addons` and external `loading_dir`
    #[cfg(unix)]
    {
        let dir = tempfile::tempdir().unwrap();
        let ext_loading = dir.path().join("external_addons");
        let ext_workshop = ext_loading.join("workshop");
        let mod_dir = dir.path().join("left4dead2");
        std::fs::create_dir_all(&ext_workshop).unwrap();
        std::fs::create_dir_all(&mod_dir).unwrap();
        std::os::unix::fs::symlink(&ext_loading, mod_dir.join("addons")).unwrap();

        let cfg = AppConfig {
            loading_dir: ext_loading.to_string_lossy().into_owned(),
            workshop_dir: ext_workshop.to_string_lossy().into_owned(),
            ..AppConfig::default()
        };
        let mod_dir_str = mod_dir.to_string_lossy().into_owned();
        let before = vec![
            mod_dir.join("addons/a.vpk").to_string_lossy().into_owned(),
            mod_dir.join("addons/b.vpk").to_string_lossy().into_owned(),
            mod_dir.join("addons/c.vpk").to_string_lossy().into_owned(),
        ];
        let ext_a = ext_loading.join("a.vpk").to_string_lossy().into_owned();
        let ext_b = ext_loading.join("b.vpk").to_string_lossy().into_owned();
        let ext_c = ext_loading.join("c.vpk").to_string_lossy().into_owned();

        assert!(
            compute_reordered_vpks(
                &before,
                &[ext_a.clone(), ext_b.clone(), ext_c.clone()],
                &cfg,
                &mod_dir_str,
            )
            .is_empty(),
            "identical order across symlink/junction aliases must not trigger reloads"
        );
        assert_eq!(
            compute_reordered_vpks(
                &before,
                &[ext_b.clone(), ext_a.clone(), ext_c],
                &cfg,
                &mod_dir_str,
            ),
            vec![ext_b, ext_a]
        );
    }
}
