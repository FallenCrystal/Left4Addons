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
    AddonBatchReport, AddonDirType, AddonFolder, AddonId, AddonSummary, AppConfig, CoreEvent,
    DashboardSnapshot, FolderId, FolderMode, IssueId, LoadoutProfile, MetadataSource, ProfileId,
    ReconcileIssueKind, SaveFolderRequest, WorkshopDependency, WorkshopFileType, WorkshopId,
    WorkshopItemRecord, WorkshopItemStatus,
};
use l4a_vpk::{write_vpk, VpkFileToWrite};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use tempfile::{tempdir, TempDir};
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

pub fn write_vpk_entries(path: impl AsRef<Path>, entries: &[(&str, &[u8])]) {
    let files: Vec<VpkFileToWrite> = entries
        .iter()
        .map(|(rel, content)| {
            let (dir, file) = rel.rsplit_once('/').unwrap_or(("", rel));
            let (filename, ext) = file.rsplit_once('.').expect("entry extension");
            VpkFileToWrite {
                ext: ext.into(),
                path: dir.into(),
                filename: filename.into(),
                content: content.to_vec(),
            }
        })
        .collect();
    write_vpk(path, &files).unwrap();
}

pub fn minimal_jpeg() -> Vec<u8> {
    vec![
        0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, 0x00, 0xff, 0xd9,
    ]
}

pub fn minimal_png() -> Vec<u8> {
    vec![
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00,
    ]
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

pub async fn serve_bytes(route: &str, bytes: Vec<u8>) -> String {
    start_router(Router::new().route(
        route,
        axum::routing::get(move || {
            let body = bytes.clone();
            async move { body }
        }),
    ))
    .await
}

pub struct EngineTestEnv {
    pub root: TempDir,
    pub loading_dir: PathBuf,
    pub workshop_dir: PathBuf,
    pub bridge: Arc<MockSteamBridge>,
    pub events: Arc<RecordedEvents>,
    pub cfg: AppConfig,
    engine: OnceLock<Arc<L4aEngine>>,
}

impl EngineTestEnv {
    pub fn new(steam_online: bool) -> Self {
        let root = tempdir().unwrap();
        let loading_dir = root.path().join("addons");
        let workshop_dir = loading_dir.join("workshop");
        std::fs::create_dir_all(&workshop_dir).unwrap();
        let cfg = AppConfig {
            loading_dir: loading_dir.to_string_lossy().into_owned(),
            workshop_dir: workshop_dir.to_string_lossy().into_owned(),
            ..Default::default()
        };
        Self {
            root,
            loading_dir,
            workshop_dir,
            bridge: Arc::new(MockSteamBridge::new(steam_online)),
            events: Arc::new(RecordedEvents::default()),
            cfg,
            engine: OnceLock::new(),
        }
    }

    pub fn with_cfg(mut self, f: impl FnOnce(&mut AppConfig)) -> Self {
        f(&mut self.cfg);
        self
    }

    pub fn engine(&self) -> &Arc<L4aEngine> {
        self.engine.get_or_init(|| {
            Arc::new(make_engine_with_events(
                self.root.path(),
                self.cfg.clone(),
                self.bridge.clone(),
                self.events.clone(),
            ))
        })
    }

    pub fn db(&self) -> &Arc<LocalDb> {
        self.engine().db()
    }

    pub fn save_cfg(&self, f: impl FnOnce(&mut AppConfig)) -> AppConfig {
        let mut cfg = self.engine().config();
        f(&mut cfg);
        self.engine().save_config(cfg).unwrap()
    }

    pub fn reopen_engine(&self) -> L4aEngine {
        make_engine_with_events(
            self.root.path(),
            self.cfg.clone(),
            self.bridge.clone(),
            self.events.clone(),
        )
    }

    pub fn paths(&self) -> AppPaths {
        AppPaths::from_runtime_dir(self.root.path().join("runtime"))
    }

    pub fn db_conn(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.paths().db_path).unwrap()
    }

    pub fn sql(&self, batch: &str) {
        self.db_conn().execute_batch(batch).unwrap();
    }

    pub fn scan(&self) -> DashboardSnapshot {
        self.engine().scan().unwrap()
    }

    pub fn snap(&self) -> DashboardSnapshot {
        self.engine().snapshot().unwrap()
    }

    pub fn vpk(&self, name: &str, title: &str, map_code: Option<&str>, bytes: &[u8]) -> PathBuf {
        let path = self.loading_dir.join(name);
        create_test_vpk(&path, title, "Author", map_code.is_some(), map_code, bytes);
        path
    }

    pub fn ws_vpk(&self, name: &str, title: &str, map_code: Option<&str>, bytes: &[u8]) -> PathBuf {
        let path = self.workshop_dir.join(name);
        create_test_vpk(&path, title, "Author", map_code.is_some(), map_code, bytes);
        path
    }

    pub fn insert_item(&self, id: u64, title: &str, ts: i64, deps: Vec<u64>) -> WorkshopItemRecord {
        let rec = item_record(id, title, ts, deps);
        self.bridge.insert_item(rec.clone());
        rec
    }

    pub fn insert_download_item(
        &self,
        id: u64,
        title: &str,
        file_url: impl Into<String>,
        deps: Vec<u64>,
    ) -> WorkshopItemRecord {
        let mut rec = item_record(id, title, 1_700_000_000, deps);
        rec.file_url = Some(file_url.into());
        self.bridge.insert_item(rec.clone());
        rec
    }

    pub fn addon_id_by_title(&self, title: &str) -> AddonId {
        self.snap()
            .addons
            .into_iter()
            .find(|a| a.title == title)
            .unwrap_or_else(|| panic!("missing addon {title}"))
            .id
    }

    pub fn addon_by_wid(&self, wid: u64) -> AddonSummary {
        self.snap()
            .addons
            .into_iter()
            .find(|a| a.workshop_id == Some(WorkshopId(wid)))
            .unwrap_or_else(|| panic!("missing workshop addon {wid}"))
    }

    pub fn issue_id(&self, kind: ReconcileIssueKind) -> IssueId {
        self.snap()
            .open_issues
            .into_iter()
            .find(|i| i.kind == kind)
            .unwrap_or_else(|| panic!("missing issue {kind:?}"))
            .id
    }

    pub fn issue_id_for_wid(&self, wid: u64) -> IssueId {
        self.snap()
            .open_issues
            .into_iter()
            .find(|i| i.workshop_id == Some(WorkshopId(wid)))
            .unwrap_or_else(|| panic!("missing issue for {wid}"))
            .id
    }

    pub fn resolve(
        &self,
        id: &IssueId,
        action: l4a_protocol::ReconcileAction,
    ) -> DashboardSnapshot {
        self.engine().resolve_issue(id, action).unwrap()
    }

    pub fn save_folder(
        &self,
        id: Option<&str>,
        parent_id: Option<&FolderId>,
        name: &str,
        mode: FolderMode,
    ) -> AddonFolder {
        self.engine()
            .save_folder(SaveFolderRequest {
                id: id.map(|s| FolderId(s.into())),
                parent_id: parent_id.cloned(),
                name: name.into(),
                mode,
                color: None,
                note: String::new(),
                sort_order: None,
            })
            .unwrap()
    }

    pub fn save_profile(
        &self,
        id: &str,
        name: &str,
        enabled_addon_ids: Vec<AddonId>,
    ) -> LoadoutProfile {
        self.engine()
            .save_profile(LoadoutProfile {
                id: ProfileId(id.into()),
                name: name.into(),
                description: String::new(),
                enabled_addon_ids,
            })
            .unwrap()
    }

    pub fn toggle(&self, id: &AddonId, enabled: bool) -> AddonBatchReport {
        self.engine()
            .toggle_addons(std::slice::from_ref(id), enabled, false)
            .unwrap()
    }

    pub fn rename(&self, id: &AddonId, new_name: &str) -> AddonBatchReport {
        self.engine()
            .apply_renames(&[(id.clone(), new_name.into())])
            .unwrap()
    }

    pub fn move_dir(&self, id: &AddonId, dir: AddonDirType) -> AddonBatchReport {
        self.engine()
            .move_addons(std::slice::from_ref(id), dir)
            .unwrap()
    }

    pub fn del(&self, id: &AddonId, files: bool, purge: bool) -> AddonBatchReport {
        self.engine()
            .delete_addons(std::slice::from_ref(id), files, purge)
            .unwrap()
    }
}
