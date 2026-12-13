use l4a_core::db::LocalDb;
use l4a_core::game::mock::MockGameHookBridge;
use l4a_core::mirror::MirrorRouter;
use l4a_core::steam::MockSteamBridge;
use l4a_core::workshop::{SourceRoutingPolicy, SteamBridgeProvider, WorkshopResolver};
use l4a_core::{AppPaths, EventSink, L4aEngine};
use l4a_protocol::{AppConfig, CoreEvent};
use l4a_vpk::{write_vpk, VpkFileToWrite};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct RecordedEvents(Mutex<Vec<CoreEvent>>);

impl RecordedEvents {
    #[allow(dead_code)]
    pub fn drain(&self) -> Vec<CoreEvent> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

impl EventSink for RecordedEvents {
    fn emit(&self, event: CoreEvent) {
        self.0.lock().unwrap().push(event);
    }
}

pub fn write_custom_vpk(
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

pub fn setup_fake_game_layout_with_hotplug(
    root: &Path,
    enable_hotplug: bool,
) -> (PathBuf, PathBuf, AppConfig) {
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
        enable_hotplug,
        enable_live_hotplug: enable_hotplug,
        ..Default::default()
    };
    (exe_path, mod_dir, cfg)
}

#[allow(dead_code)]
pub fn setup_fake_game_layout(root: &Path) -> (PathBuf, PathBuf, AppConfig) {
    setup_fake_game_layout_with_hotplug(root, true)
}

pub fn make_engine_with_hook(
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
        vec![Arc::new(SteamBridgeProvider::new(steam_bridge.clone()))],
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
