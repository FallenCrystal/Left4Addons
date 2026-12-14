#![allow(dead_code)]

pub mod game;

use axum::Router;
use chrono::Utc;
use l4a_core::db::LocalDb;
use l4a_core::game::mock::MockGameHookBridge;
use l4a_core::mirror::MirrorRouter;
use l4a_core::steam::MockSteamBridge;
use l4a_core::workshop::{SourceRoutingPolicy, SteamBridgeProvider, WorkshopResolver};
use l4a_core::{AppPaths, EventSink, L4aEngine, NullEventSink};
use l4a_protocol::{
    AppConfig, CoreEvent, MetadataSource, WorkshopDependency, WorkshopFileType, WorkshopId,
    WorkshopItemRecord, WorkshopItemStatus,
};
use l4a_vpk::{write_vpk, VpkFileToWrite};
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

pub async fn start_router(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

pub fn create_test_vpk(
    path: &Path,
    title: &str,
    author: &str,
    campaign: bool,
    map_code: Option<&str>,
    extra_bytes: &[u8],
) {
    let addoninfo = format!(
        "\"AddonInfo\"\n{{\n    \"addonSteamAppID\" \"550\"\n    \"addonversion\" \"1.0\"\n    \"addontitle\" \"{title}\"\n    \"addonauthor\" \"{author}\"\n    \"addonContent_Campaign\" \"{}\"\n}}\n",
        if campaign { "1" } else { "0" }
    );
    let mut entries = vec![
        VpkFileToWrite {
            ext: "txt".into(),
            path: "".into(),
            filename: "addoninfo".into(),
            content: addoninfo.into_bytes(),
        },
        VpkFileToWrite {
            ext: "bin".into(),
            path: "data".into(),
            filename: "payload".into(),
            content: extra_bytes.to_vec(),
        },
    ];
    if let Some(code) = map_code {
        entries.push(VpkFileToWrite {
            ext: "bsp".into(),
            path: "maps".into(),
            filename: code.into(),
            content: format!("BSP_{code}").into_bytes(),
        });
    }
    write_vpk(path, &entries).unwrap();
}

fn make_engine_inner(
    root: &Path,
    config: AppConfig,
    bridge: Arc<MockSteamBridge>,
    hook_bridge: Option<Arc<MockGameHookBridge>>,
    events: Arc<dyn EventSink>,
) -> L4aEngine {
    let paths = AppPaths::from_runtime_dir(root.join("runtime"));
    let db = Arc::new(LocalDb::open(&paths.db_path).unwrap());
    let mirror = Arc::new(MirrorRouter::empty());
    let resolver = Arc::new(WorkshopResolver::new(
        vec![Arc::new(SteamBridgeProvider::new(bridge.clone()))],
        SourceRoutingPolicy::default(),
    ));
    match hook_bridge {
        Some(hook) => L4aEngine::with_dependencies_and_game_hook(
            paths, db, config, mirror, bridge, resolver, hook, events,
        ),
        None => L4aEngine::with_dependencies(paths, db, config, mirror, bridge, resolver, events),
    }
    .unwrap()
}

pub fn make_engine(root: &Path, config: AppConfig, bridge: Arc<MockSteamBridge>) -> L4aEngine {
    make_engine_inner(root, config, bridge, None, Arc::new(NullEventSink))
}

pub fn make_engine_with_events(
    root: &Path,
    config: AppConfig,
    bridge: Arc<MockSteamBridge>,
    events: Arc<dyn EventSink>,
) -> L4aEngine {
    make_engine_inner(root, config, bridge, None, events)
}

#[derive(Default)]
pub struct RecordedEvents(Mutex<Vec<CoreEvent>>);

impl RecordedEvents {
    pub fn drain(&self) -> Vec<CoreEvent> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

impl EventSink for RecordedEvents {
    fn emit(&self, event: CoreEvent) {
        self.0.lock().unwrap().push(event);
    }
}

pub fn item_record(id: u64, title: &str, ts: i64, deps: Vec<u64>) -> WorkshopItemRecord {
    WorkshopItemRecord {
        workshop_id: WorkshopId::new(id).unwrap(),
        file_type: WorkshopFileType::Item,
        status: WorkshopItemStatus::Active,
        title: title.to_string(),
        description: Some("desc".into()),
        creator_steam_id: Some("76561198000000001".into()),
        creator_name: Some("Mapper".into()),
        preview_url: None,
        previews: Vec::new(),
        file_url: None,
        file_size: Some(1024),
        time_created: Some(1_700_000_000),
        time_updated: Some(ts),
        tags: vec!["Campaign".into()],
        dependencies: deps
            .into_iter()
            .map(|d| WorkshopDependency {
                workshop_id: WorkshopId::new(d).unwrap(),
                title: None,
                required: true,
            })
            .collect(),
        collection_children: Vec::new(),
        subscriptions: None,
        favorites: None,
        source: MetadataSource::SteamworksSdk,
        fetched_at: Utc::now(),
    }
}
