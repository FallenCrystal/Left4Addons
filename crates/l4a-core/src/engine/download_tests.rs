use super::{EventSink, L4aEngine, NullEventSink};
use crate::config::AppPaths;
use crate::db::LocalDb;
use crate::error::CoreError;
use crate::game::mock::{MockGameHookBridge, MockHookCall};
use crate::game::{DiscoveredGameProcess, GameInstanceManager};
use crate::mirror::MirrorRouter;
use crate::steam::MockSteamBridge;
use crate::workshop::{
    DownloadProgress, DownloadRequest, DownloadResult, ProgressSink, SourceRoutingPolicy,
    SteamBridgeProvider, WorkshopError, WorkshopResolver,
};
use l4a_protocol::{
    AddonDirType, AddonId, AddonOperationOutcome, AddonSummary, AppConfig, BundleRecord, CoreEvent,
    FolderId, FolderMode, GameInstanceState, LoadoutProfile, ProfileId, SaveFolderRequest, TaskId,
    TaskKind, TaskRecord, TaskStatus, WorkshopId,
};
use l4a_vpk::{inspect_dummy_vpk, DummyInspection};
use std::fs;
use std::sync::Arc;
use std::time::Duration;
use tempfile::tempdir;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{sleep, timeout};

#[path = "../../tests/support/mod.rs"]
mod support;

use support::{create_test_vpk, item_record, make_engine, make_engine_with_events, RecordedEvents};

fn stage_vpk(
    request: DownloadRequest,
    progress: ProgressSink,
    bytes: &[u8],
) -> Result<DownloadResult, WorkshopError> {
    fs::write(&request.dest_path, bytes)?;
    let size = bytes.len() as u64;
    progress(DownloadProgress {
        workshop_id: request.workshop_id,
        downloaded: size,
        total: Some(size),
        percent: 100,
        speed_bps: Some(size),
    });
    Ok(DownloadResult {
        dest_path: request.dest_path,
        bytes_written: size,
        resumed_from: 0,
    })
}

async fn update_from_fixture(
    engine: &L4aEngine,
    wid: WorkshopId,
    bytes: &[u8],
) -> Result<AddonSummary, CoreError> {
    engine
        .transfer_workshop_item_with(wid, true, None, |request, _, progress| async move {
            stage_vpk(request, progress, bytes)
        })
        .await
}

#[tokio::test]
async fn workshop_update_preserves_customization_and_links_and_rolls_back_on_error() {
    let dir = tempdir().unwrap();
    let loading = dir.path().join("addons");
    let workshop = loading.join("workshop");
    std::fs::create_dir_all(&workshop).unwrap();
    let wid = WorkshopId(880001);
    let dummy = workshop.join(format!("{wid}.vpk"));
    create_test_vpk(
        &dummy,
        "Old title",
        "Author",
        true,
        Some("old_map"),
        b"old contents",
    );
    let original_bytes = std::fs::read(&dummy).unwrap();
    let bridge = Arc::new(MockSteamBridge::new(true));
    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_events(
        dir.path(),
        AppConfig {
            loading_dir: loading.to_str().unwrap().into(),
            workshop_dir: workshop.to_str().unwrap().into(),
            enable_dummy_bypass: true,
            ..Default::default()
        },
        bridge.clone(),
        events.clone(),
    );
    let aid = engine.scan().unwrap().addons[0].id.clone();
    let ids = std::slice::from_ref(&aid);
    let moved = engine.move_addons(ids, AddonDirType::Loading).unwrap();
    assert_eq!(moved.items[0].outcome, AddonOperationOutcome::Applied);
    let name = "Custom addon.vpk";
    let renamed = engine.apply_renames(&[(aid.clone(), name.into())]).unwrap();
    assert_eq!(renamed.items[0].outcome, AddonOperationOutcome::Applied);
    let toggled = engine.toggle_addons(ids, false, false).unwrap();
    assert_eq!(toggled.items[0].outcome, AddonOperationOutcome::Applied);
    let destination = loading.join(format!("{name}.disabled"));
    let dummy_before = std::fs::read(&dummy).unwrap();

    let mut legacy = engine.db().get_addon(&aid).unwrap().unwrap();
    engine.db().delete_addon_record(&aid).unwrap();
    legacy.id = AddonId("legacy-addon-id".into());
    legacy.local_time_updated = Some(1700000000);
    engine.db().upsert_addon(&legacy).unwrap();
    let aid = legacy.id;
    let old_snapshot = item_record(wid.0, "Old remote metadata", 1700000001, vec![880002]);
    engine
        .db()
        .upsert_workshop_snapshot(&old_snapshot, true)
        .unwrap();
    let original = engine.db().get_addon(&aid).unwrap().unwrap();
    assert!(original.update_available);
    let bundle = engine
        .create_manual_bundle("Manual bundle".into(), vec![aid.clone()])
        .unwrap();
    let folder = engine
        .save_folder(SaveFolderRequest {
            id: Some(FolderId("update-folder".into())),
            parent_id: None,
            name: "Custom folder".into(),
            mode: FolderMode::Normal,
            color: None,
            note: String::new(),
            sort_order: None,
        })
        .unwrap();
    let folder = engine
        .set_folder_addons(&folder.id, std::slice::from_ref(&aid))
        .unwrap();
    let profile = engine
        .save_profile(LoadoutProfile {
            id: ProfileId("update-profile".into()),
            name: "Local profile".into(),
            description: String::new(),
            enabled_addon_ids: vec![aid.clone()],
        })
        .unwrap();

    let vpk = dir.path().join("updated.vpk");
    create_test_vpk(
        &vpk,
        "New title",
        "Author",
        true,
        Some("new_map"),
        b"updated contents",
    );
    let updated_bytes = std::fs::read(&vpk).unwrap();
    let mut new_snapshot = item_record(wid.0, "Updated remote metadata", 1700000002, vec![]);
    new_snapshot.file_url = Some("https://example.invalid/updated.vpk".into());
    new_snapshot.preview_url = Some("https://example.com/updated.jpg".into());
    bridge.insert_item(new_snapshot.clone());
    assert!(matches!(
        update_from_fixture(&engine, wid, &dummy_before).await,
        Err(CoreError::Vpk(_))
    ));
    assert_eq!(std::fs::read(&destination).unwrap(), original_bytes);

    let sql = rusqlite::Connection::open(dir.path().join("runtime/l4a_v2.db")).unwrap();
    sql.execute_batch(
        "CREATE TRIGGER fail_completion BEFORE UPDATE ON tasks
         WHEN NEW.status = 'completed' BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
    )
    .unwrap();
    assert!(matches!(
        update_from_fixture(&engine, wid, &updated_bytes).await,
        Err(CoreError::Db(_))
    ));
    assert_eq!(std::fs::read(&destination).unwrap(), original_bytes);
    assert_eq!(std::fs::read(&dummy).unwrap(), dummy_before);
    assert_eq!(engine.db().get_addon(&aid).unwrap().unwrap(), original);
    assert_eq!(
        engine
            .db()
            .get_workshop_snapshot(wid)
            .unwrap()
            .unwrap()
            .time_updated,
        old_snapshot.time_updated
    );
    assert!(engine
        .db()
        .list_tasks()
        .unwrap()
        .iter()
        .all(|task| task.status == TaskStatus::Failed));
    assert!(!events
        .drain()
        .iter()
        .any(|event| matches!(event, CoreEvent::DownloadProgress { percent: 100, .. })));
    sql.execute_batch("DROP TRIGGER fail_completion").unwrap();

    let updated = update_from_fixture(&engine, wid, &updated_bytes)
        .await
        .unwrap();
    let DummyInspection::RealVpk {
        content_hash,
        file_size,
        ..
    } = inspect_dummy_vpk(vpk)
    else {
        panic!("invalid update fixture");
    };
    assert_eq!(updated.id, aid);
    assert_eq!(updated.current_path.as_deref(), destination.to_str());
    assert_eq!(updated.current_file_name.as_deref(), Some(name));
    assert_eq!(updated.primary_dir, Some(AddonDirType::Loading));
    assert!(!updated.enabled);
    assert_eq!(std::fs::read(&destination).unwrap(), updated_bytes);
    assert!(!loading.join(name).exists());
    assert_eq!(updated.content_hash.as_deref(), Some(content_hash.as_str()));
    assert_ne!(updated.content_hash, original.content_hash);
    assert_eq!(updated.file_size, file_size);
    assert_eq!(updated.files_count, 3);
    assert_eq!(updated.maps[0].code, "new_map");
    assert_eq!(updated.addon_info["addontitle"], "New title");
    assert_eq!(updated.cover_image, new_snapshot.preview_url);
    assert_eq!(updated.local_time_updated, new_snapshot.time_updated);
    assert_eq!(updated.remote_time_updated, new_snapshot.time_updated);
    assert!(!updated.update_available);
    assert!(updated.has_dummy_bypass);
    let DummyInspection::Dummy(meta) = inspect_dummy_vpk(&dummy) else {
        panic!("expected regenerated Dummy");
    };
    assert_eq!(meta.schema_version, 2);
    assert_eq!(meta.workshop_id, Some(wid));
    assert_eq!(meta.original_hash, Some(content_hash));
    assert_eq!(meta.original_size, Some(file_size));
    assert_eq!(meta.original_time_updated, new_snapshot.time_updated);
    let snapshot = engine.snapshot().unwrap();
    let expected_bundle = BundleRecord {
        maps: updated.maps.clone(),
        cover_image: updated.cover_image.clone(),
        ..bundle
    };
    assert_eq!(snapshot.addons, vec![updated]);
    assert_eq!(snapshot.bundles, vec![expected_bundle]);
    assert_eq!(snapshot.folders, vec![folder]);
    assert_eq!(snapshot.profiles, vec![profile]);
    assert_eq!(
        engine.db().get_workshop_snapshot(wid).unwrap().unwrap(),
        new_snapshot
    );
    let task = &snapshot.tasks[0];
    assert_eq!(task.kind, TaskKind::Download);
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(
        task.target_title.as_deref(),
        Some("Updated remote metadata")
    );
    assert_eq!(task.progress_percent, 100);
    assert!(matches!(events.drain().as_slice(), [..,
        CoreEvent::DownloadProgress {
            task_id,
            workshop_id,
            title,
            downloaded,
            total: Some(total),
            percent: 100,
            ..
        },
        CoreEvent::SnapshotUpdated { external_change: false },
    ] if task_id == &task.id
        && *workshop_id == wid
        && title.as_deref() == Some("Updated remote metadata")
        && *downloaded == file_size
        && *total == file_size));
}

#[tokio::test]
async fn workshop_update_can_replace_an_addon_in_the_workshop_directory() {
    let dir = tempdir().unwrap();
    let workshop = dir.path().join("workshop");
    std::fs::create_dir(&workshop).unwrap();
    let wid = WorkshopId(880003);
    let destination = workshop.join(format!("{wid}.vpk.disabled"));
    create_test_vpk(
        &destination,
        "Old title",
        "Author",
        false,
        None,
        b"old contents",
    );
    let vpk = dir.path().join("replacement.vpk");
    create_test_vpk(&vpk, "New title", "Author", false, None, b"new contents");
    let bytes = std::fs::read(vpk).unwrap();
    let bridge = Arc::new(MockSteamBridge::new(true));
    let engine = make_engine(
        dir.path(),
        AppConfig {
            workshop_dir: workshop.to_str().unwrap().into(),
            enable_dummy_bypass: true,
            ..Default::default()
        },
        bridge.clone(),
    );
    let mut addon = engine.scan().unwrap().addons.remove(0);
    addon.cover_image = Some("old-cover.jpg".into());
    addon.local_time_updated = Some(1700000000);
    engine.db().upsert_addon(&addon).unwrap();
    let mut item = item_record(wid.0, "Replacement", 1700000001, vec![]);
    item.preview_url = Some("https://example.com/old-cover.jpg".into());
    engine.db().upsert_workshop_snapshot(&item, false).unwrap();
    item.time_updated = None;
    item.preview_url = None;
    item.file_url = Some("https://example.invalid/replacement.vpk".into());
    bridge.insert_item(item);
    assert!(matches!(
        engine.update_workshop_item(WorkshopId(880004)).await,
        Err(CoreError::NotFound(_))
    ));

    let updated = update_from_fixture(&engine, wid, &bytes).await.unwrap();
    assert_eq!(updated.id, addon.id);
    assert_eq!(updated.primary_dir, Some(AddonDirType::Workshop));
    assert_eq!(updated.current_path.as_deref(), destination.to_str());
    assert!(!updated.enabled);
    assert!(!updated.has_dummy_bypass);
    assert_eq!(std::fs::read(&destination).unwrap(), bytes);
    assert!(!workshop.join(format!("{wid}.vpk")).exists());
    assert_eq!(updated.local_time_updated, None);
    assert_eq!(updated.remote_time_updated, None);
    assert_eq!(updated.cover_image, None);
    assert_eq!(engine.snapshot().unwrap().addons, vec![updated]);

    std::fs::remove_file(destination).unwrap();
    assert!(matches!(
        engine.update_workshop_item(wid).await,
        Err(CoreError::NotFound(_))
    ));
}

type PendingVpk = (WorkshopId, oneshot::Sender<()>);

#[derive(Clone)]
struct GatedVpk {
    bytes: Arc<[u8]>,
    requested: mpsc::UnboundedSender<PendingVpk>,
}

impl GatedVpk {
    fn new(bytes: Vec<u8>) -> (Self, mpsc::UnboundedReceiver<PendingVpk>) {
        let (requested, receiver) = mpsc::unbounded_channel();
        (
            Self {
                bytes: bytes.into(),
                requested,
            },
            receiver,
        )
    }

    async fn transfer(
        self,
        engine: &L4aEngine,
        wid: WorkshopId,
        update: bool,
    ) -> Result<AddonSummary, CoreError> {
        engine
            .transfer_workshop_item_with(
                wid,
                update,
                None,
                |request, cancel, progress| async move {
                    let (release, gated) = oneshot::channel();
                    self.requested.send((request.workshop_id, release)).unwrap();
                    tokio::select! {
                        _ = cancel.cancelled() => return Err(WorkshopError::Cancelled),
                        result = gated => result.unwrap(),
                    }
                    stage_vpk(request, progress, &self.bytes)
                },
            )
            .await
    }
}

fn download_task(engine: &L4aEngine, wid: WorkshopId) -> Option<TaskRecord> {
    engine
        .db()
        .list_tasks()
        .unwrap()
        .into_iter()
        .find(|task| task.kind == TaskKind::Download && task.target_id == wid.to_string())
}

fn download_status(engine: &L4aEngine, wid: WorkshopId) -> Option<TaskStatus> {
    download_task(engine, wid).map(|task| task.status)
}

async fn wait_for_queued_download(engine: &L4aEngine, wid: WorkshopId) -> TaskRecord {
    timeout(Duration::from_secs(5), async {
        loop {
            if let Some(task) =
                download_task(engine, wid).filter(|t| t.status == TaskStatus::Queued)
            {
                return task;
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("download should enter the queue")
}

async fn expect_vpk_request(
    requests: &mut mpsc::UnboundedReceiver<PendingVpk>,
    expected: WorkshopId,
) -> oneshot::Sender<()> {
    let (wid, release) = timeout(Duration::from_secs(5), requests.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(wid, expected);
    release
}

#[tokio::test]
async fn installs_and_updates_share_a_resizable_queue_with_queued_cancellation() {
    let dir = tempdir().unwrap();
    let loading = dir.path().join("addons");
    let workshop = loading.join("workshop");
    std::fs::create_dir_all(&workshop).unwrap();
    let (install_id, update_id, cancelled_id, next_id) = (
        WorkshopId(890001),
        WorkshopId(890002),
        WorkshopId(890003),
        WorkshopId(890004),
    );
    create_test_vpk(
        &loading.join(format!("{update_id}.vpk")),
        "Installed",
        "Author",
        false,
        None,
        b"old",
    );
    let fixture = dir.path().join("download.vpk");
    create_test_vpk(&fixture, "Download", "Author", false, None, b"new");
    let (fixture, mut requests) = GatedVpk::new(std::fs::read(fixture).unwrap());
    let bridge = Arc::new(MockSteamBridge::new(true));
    for wid in [install_id, update_id, next_id] {
        let mut item = item_record(wid.0, "Download", 1700000000, vec![]);
        item.file_url = Some(format!("https://example.invalid/{wid}.vpk"));
        bridge.insert_item(item);
    }
    let events = Arc::new(RecordedEvents::default());
    let engine = Arc::new(make_engine_with_events(
        dir.path(),
        AppConfig {
            loading_dir: loading.to_str().unwrap().into(),
            workshop_dir: workshop.to_str().unwrap().into(),
            download_concurrency: 1,
            source_order: vec!["steamworks-sdk".into()],
            ..Default::default()
        },
        bridge,
        events.clone(),
    ));
    engine.scan().unwrap();
    engine
        .db()
        .upsert_workshop_snapshot(
            &item_record(next_id.0, "Cached collection title", 1700000000, vec![]),
            true,
        )
        .unwrap();
    let install = |wid| {
        let engine = engine.clone();
        let fixture = fixture.clone();
        tokio::spawn(async move { fixture.transfer(&engine, wid, false).await })
    };
    let first = install(install_id);
    let release_first = expect_vpk_request(&mut requests, install_id).await;
    assert_eq!(
        download_status(&engine, install_id),
        Some(TaskStatus::Running)
    );
    events.drain();
    let snapshot_updated = [CoreEvent::SnapshotUpdated {
        external_change: false,
    }];

    let update = tokio::spawn({
        let engine = engine.clone();
        let fixture = fixture.clone();
        async move { fixture.transfer(&engine, update_id, true).await }
    });
    wait_for_queued_download(&engine, update_id).await;
    assert_eq!(events.drain(), snapshot_updated);

    let cancelled = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .download_workshop_item_with_title(cancelled_id, Some(" Search result title "))
                .await
        }
    });
    let queued = wait_for_queued_download(&engine, cancelled_id).await;
    assert_eq!(queued.target_title.as_deref(), Some("Search result title"));
    assert_eq!(events.drain(), snapshot_updated);
    assert!(engine.cancel_download(cancelled_id));
    assert!(matches!(
        timeout(Duration::from_secs(5), cancelled)
            .await
            .unwrap()
            .unwrap(),
        Err(CoreError::Workshop(WorkshopError::Cancelled))
    ));
    let task = download_task(&engine, cancelled_id).unwrap();
    assert_eq!(task.status, TaskStatus::Cancelled);
    assert_eq!(task.target_title, queued.target_title);
    assert_eq!(events.drain(), snapshot_updated);
    assert!(!engine.cancel_download(cancelled_id));
    assert!(requests.try_recv().is_err());

    let mut config = engine.config();
    config.download_concurrency = 2;
    engine.save_config(config.clone()).unwrap();
    let release_update = expect_vpk_request(&mut requests, update_id).await;
    assert_eq!(
        download_status(&engine, update_id),
        Some(TaskStatus::Running)
    );
    assert!(matches!(events.drain().as_slice(), [
        CoreEvent::SnapshotUpdated { external_change: false },
        CoreEvent::DownloadProgress { workshop_id, .. },
    ] if *workshop_id == update_id));

    config.download_concurrency = 1;
    engine.save_config(config).unwrap();
    let next = install(next_id);
    let queued = wait_for_queued_download(&engine, next_id).await;
    assert_eq!(
        queued.target_title.as_deref(),
        Some("Cached collection title")
    );
    assert_eq!(events.drain(), snapshot_updated);
    release_first.send(()).unwrap();
    timeout(Duration::from_secs(5), first)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(timeout(Duration::from_millis(50), requests.recv())
        .await
        .is_err());
    assert_eq!(download_status(&engine, next_id), Some(TaskStatus::Queued));

    release_update.send(()).unwrap();
    timeout(Duration::from_secs(5), update)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    expect_vpk_request(&mut requests, next_id)
        .await
        .send(())
        .unwrap();
    timeout(Duration::from_secs(5), next)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    for wid in [install_id, update_id, next_id] {
        assert_eq!(download_status(&engine, wid), Some(TaskStatus::Completed));
    }
}

#[tokio::test]
async fn workshop_update_detects_a_rename_during_transfer() {
    let dir = tempdir().unwrap();
    let loading = dir.path().join("addons");
    std::fs::create_dir(&loading).unwrap();
    let wid = WorkshopId(890005);
    let path = loading.join(format!("{wid}.vpk"));
    create_test_vpk(&path, "Installed", "Author", false, None, b"old");
    let original = std::fs::read(&path).unwrap();
    let fixture = dir.path().join("download.vpk");
    create_test_vpk(&fixture, "Update", "Author", false, None, b"new");
    let (fixture, mut requests) = GatedVpk::new(std::fs::read(fixture).unwrap());
    let bridge = Arc::new(MockSteamBridge::new(true));
    let mut item = item_record(wid.0, "Update", 1700000000, vec![]);
    item.file_url = Some(format!("https://example.invalid/{wid}.vpk"));
    bridge.insert_item(item);
    let engine = Arc::new(make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading.to_str().unwrap().into(),
            ..Default::default()
        },
        bridge,
    ));
    let aid = engine.scan().unwrap().addons[0].id.clone();

    let update = tokio::spawn({
        let engine = engine.clone();
        async move { fixture.transfer(&engine, wid, true).await }
    });
    let release = expect_vpk_request(&mut requests, wid).await;
    let renamed = engine
        .apply_renames(&[(aid, "New local name.vpk".into())])
        .unwrap();
    assert_eq!(renamed.items[0].outcome, AddonOperationOutcome::Applied);
    release.send(()).unwrap();

    assert!(matches!(
        timeout(Duration::from_secs(5), update)
            .await
            .unwrap()
            .unwrap(),
        Err(CoreError::Conflict(_))
    ));
    assert!(!path.exists());
    assert_eq!(
        std::fs::read(loading.join("New local name.vpk")).unwrap(),
        original
    );
    assert!(engine.db().get_workshop_snapshot(wid).unwrap().is_none());
    assert_eq!(download_status(&engine, wid), Some(TaskStatus::Failed));
}

#[tokio::test]
async fn a_completed_workshop_download_uses_the_installation_selected_during_transfer() {
    let root = tempdir().unwrap();
    let original_game = root.path().join("original-game");
    let selected_game = root.path().join("selected-game");
    for game in [&original_game, &selected_game] {
        fs::create_dir_all(game.join("left4dead2")).unwrap();
        fs::write(game.join("left4dead2.exe"), b"fake executable").unwrap();
    }
    let loading = root.path().join("addons");
    let workshop = loading.join("workshop");
    fs::create_dir_all(&workshop).unwrap();
    let wid = WorkshopId(890006);
    let vpk = root.path().join("fixture.vpk");
    create_test_vpk(&vpk, "Downloaded Skin", "Author", false, None, b"skin");
    let (fixture, mut requests) = GatedVpk::new(fs::read(vpk).unwrap());
    let steam = Arc::new(MockSteamBridge::new(true));
    let mut item = item_record(wid.0, "Downloaded Skin", 1700000000, vec![]);
    item.file_url = Some(format!("https://example.invalid/{wid}.vpk"));
    steam.insert_item(item);
    let mut cfg = AppConfig {
        loading_dir: loading.to_string_lossy().into_owned(),
        workshop_dir: workshop.to_string_lossy().into_owned(),
        game_exe_path: Some(
            original_game
                .join("left4dead2.exe")
                .to_string_lossy()
                .into_owned(),
        ),
        enable_hotplug: true,
        enable_live_hotplug: true,
        ..Default::default()
    };
    let hook = Arc::new(MockGameHookBridge::new());
    let mut engine = make_engine(root.path(), cfg.clone(), steam);
    engine.game_manager = Arc::new(GameInstanceManager::new(
        hook.clone(),
        Arc::new(NullEventSink),
    ));
    let engine = Arc::new(engine);
    let download = tokio::spawn({
        let engine = engine.clone();
        async move { fixture.transfer(&engine, wid, false).await }
    });
    let release = expect_vpk_request(&mut requests, wid).await;

    let exe = selected_game
        .join("left4dead2.exe")
        .to_string_lossy()
        .into_owned();
    cfg.game_exe_path = Some(exe.clone());
    hook.set_process(DiscoveredGameProcess::InsecureInstance {
        pid: 5512,
        exe_path: Some(exe),
        engine_ready: true,
    });
    engine.save_config(cfg).unwrap();
    assert_eq!(
        engine.attach_game_hook().await.unwrap().state,
        GameInstanceState::HookReady
    );
    hook.clear_calls();
    release.send(()).unwrap();

    let addon = timeout(Duration::from_secs(5), download)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let path = addon.current_path.unwrap();
    assert!(hook.calls().iter().any(
        |call| matches!(call, MockHookCall::ApplyHotplug { pid: 5512, mount_vpks, .. }
        if mount_vpks.contains(&path))
    ));
}

#[tokio::test]
async fn download_migrates_legacy_tasks_table_and_emits_title_in_progress() {
    let dir = tempdir().unwrap();
    let loading = dir.path().join("addons");
    std::fs::create_dir(&loading).unwrap();

    // Seed an older SQLite database whose `tasks` table lacks `target_title`.
    let db_path = AppPaths::from_runtime_dir(dir.path().join("runtime")).db_path;
    std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE tasks (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                status TEXT NOT NULL,
                target_id TEXT NOT NULL,
                progress_percent INTEGER NOT NULL DEFAULT 0,
                message TEXT,
                error TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            INSERT INTO tasks (id, kind, status, target_id, progress_percent, message, error, created_at, updated_at)
            VALUES ('legacy-1', 'download', 'completed', '111222', 100, '下载完成', NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:01:00Z');
            "#,
        )
        .unwrap();
    }

    let wid = WorkshopId(890006);
    let fixture = dir.path().join("campaign.vpk");
    create_test_vpk(
        &fixture,
        "Dark Carnival Remix",
        "Author",
        true,
        None,
        b"vpk",
    );
    let bytes = std::fs::read(&fixture).unwrap();

    let bridge = Arc::new(MockSteamBridge::new(true));
    let mut item = item_record(wid.0, "Dark Carnival Remix", 1700000100, vec![]);
    item.file_url = Some(format!("https://example.invalid/{wid}.vpk"));
    item.file_size = Some(bytes.len() as u64);
    bridge.insert_item(item);

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_events(
        dir.path(),
        AppConfig {
            loading_dir: loading.to_str().unwrap().into(),
            ..Default::default()
        },
        bridge,
        events.clone(),
    );

    engine
        .transfer_workshop_item_with(
            wid,
            false,
            Some("Search title"),
            |request, _, progress| async move { stage_vpk(request, progress, &bytes) },
        )
        .await
        .unwrap();

    let tasks = engine.db().list_tasks().unwrap();
    let newest = tasks
        .iter()
        .find(|t| t.target_id == wid.to_string())
        .unwrap();
    assert_eq!(newest.target_title.as_deref(), Some("Dark Carnival Remix"));
    let legacy = tasks.iter().find(|t| t.id.as_str() == "legacy-1").unwrap();
    assert_eq!(legacy.target_title, None);

    let progress_events: Vec<_> = events
        .drain()
        .into_iter()
        .filter(|ev| matches!(ev, CoreEvent::DownloadProgress { .. }))
        .collect();
    assert!(progress_events.len() >= 2);
    assert!(progress_events.iter().all(|ev| matches!(
        ev,
        CoreEvent::DownloadProgress {
            title: Some(title),
            ..
        } if title == "Dark Carnival Remix"
    )));
}

#[test]
fn clear_task_and_clear_finished_tasks_preserve_active_entries() {
    let dir = tempdir().unwrap();
    let loading = dir.path().join("addons");
    fs::create_dir(&loading).unwrap();
    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_events(
        dir.path(),
        AppConfig {
            loading_dir: loading.to_str().unwrap().into(),
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
        events.clone(),
    );

    let now = chrono::Utc::now();
    let make_record = |id: &str, status: TaskStatus| TaskRecord {
        id: TaskId(id.into()),
        kind: TaskKind::Download,
        status,
        target_id: format!("wid-{id}"),
        target_title: Some(format!("Addon {id}")),
        progress_percent: if status == TaskStatus::Completed {
            100
        } else {
            0
        },
        message: None,
        error: None,
        created_at: now,
        updated_at: now,
    };

    for record in [
        make_record("done-1", TaskStatus::Completed),
        make_record("fail-1", TaskStatus::Failed),
        make_record("cancel-1", TaskStatus::Cancelled),
        make_record("run-1", TaskStatus::Running),
        make_record("queue-1", TaskStatus::Queued),
    ] {
        engine.db().save_task(&record).unwrap();
    }
    events.drain();

    assert!(matches!(
        engine.clear_task(&TaskId("   ".into())),
        Err(CoreError::InvalidInput(_))
    ));
    assert!(matches!(
        engine.clear_task(&TaskId("run-1".into())),
        Err(CoreError::Conflict(_))
    ));
    assert!(matches!(
        engine.clear_task(&TaskId("queue-1".into())),
        Err(CoreError::Conflict(_))
    ));
    assert!(events.drain().is_empty());

    assert!(engine.clear_task(&TaskId("done-1".into())).unwrap());
    assert_eq!(events.drain().len(), 1);
    assert!(!engine.clear_task(&TaskId("done-1".into())).unwrap());
    assert!(events.drain().is_empty());

    let cleared = engine.clear_finished_tasks().unwrap();
    assert_eq!(cleared, 2);
    assert_eq!(events.drain().len(), 1);

    let remaining_ids: Vec<String> = engine
        .db()
        .list_tasks()
        .unwrap()
        .into_iter()
        .map(|t| t.id.0)
        .collect();
    assert_eq!(remaining_ids.len(), 2);
    assert!(remaining_ids.contains(&"run-1".to_string()));
    assert!(remaining_ids.contains(&"queue-1".to_string()));
}

#[test]
fn open_default_cancels_interrupted_tasks_from_previous_session() {
    let dir = tempdir().unwrap();
    let runtime_dir = dir.path().join("runtime");
    let paths = AppPaths::from_runtime_dir(&runtime_dir);
    paths.ensure_dirs().unwrap();

    let db = LocalDb::open(&paths.db_path).unwrap();
    let now = chrono::Utc::now();
    for (id, status) in [
        ("stale-running", TaskStatus::Running),
        ("stale-queued", TaskStatus::Queued),
        ("done-prev", TaskStatus::Completed),
    ] {
        db.save_task(&TaskRecord {
            id: TaskId(id.into()),
            kind: TaskKind::Download,
            status,
            target_id: "12345".into(),
            target_title: Some("Crash Test".into()),
            progress_percent: 50,
            message: None,
            error: None,
            created_at: now,
            updated_at: now,
        })
        .unwrap();
    }
    drop(db);
    rusqlite::Connection::open(&paths.db_path)
        .unwrap()
        .execute(
            "INSERT INTO tasks (id, kind, status, target_id, target_title, progress_percent, message, error, created_at, updated_at)
             VALUES ('stale-legacy', 'download', 'pending', '12345', 'Legacy Status', 0, NULL, NULL, ?1, ?1)",
            rusqlite::params![now.to_rfc3339()],
        )
        .unwrap();

    let engine = L4aEngine::open_default(&runtime_dir, Arc::new(NullEventSink)).unwrap();
    let tasks = engine.db().list_tasks().unwrap();
    assert_eq!(tasks.len(), 4);
    for stale_id in ["stale-running", "stale-queued", "stale-legacy"] {
        assert_eq!(
            tasks
                .iter()
                .find(|t| t.id.as_str() == stale_id)
                .unwrap()
                .status,
            TaskStatus::Cancelled
        );
    }
    assert_eq!(
        tasks
            .iter()
            .find(|t| t.id.as_str() == "done-prev")
            .unwrap()
            .status,
        TaskStatus::Completed
    );

    assert_eq!(engine.clear_finished_tasks().unwrap(), 4);
    assert!(engine.db().list_tasks().unwrap().is_empty());
}

#[tokio::test]
async fn clear_finished_tasks_during_in_flight_download_preserves_active_transfer() {
    let dir = tempdir().unwrap();
    let loading = dir.path().join("addons");
    fs::create_dir(&loading).unwrap();

    let wid = WorkshopId(890099);
    let fixture = dir.path().join("active.vpk");
    create_test_vpk(
        &fixture,
        "In-Flight Campaign",
        "Author",
        true,
        None,
        b"vpk-data",
    );
    let bytes = fs::read(&fixture).unwrap();

    let bridge = Arc::new(MockSteamBridge::new(true));
    let mut item = item_record(wid.0, "In-Flight Campaign", 1700000200, vec![]);
    item.file_url = Some(format!("https://example.invalid/{wid}.vpk"));
    item.file_size = Some(bytes.len() as u64);
    bridge.insert_item(item);

    let engine = Arc::new(make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading.to_str().unwrap().into(),
            ..Default::default()
        },
        bridge,
    ));

    let now = chrono::Utc::now();
    engine
        .db()
        .save_task(&TaskRecord {
            id: TaskId("history-old".into()),
            kind: TaskKind::Sync,
            status: TaskStatus::Completed,
            target_id: "workshop-sync".into(),
            target_title: None,
            progress_percent: 100,
            message: Some("done".into()),
            error: None,
            created_at: now,
            updated_at: now,
        })
        .unwrap();

    let (started_tx, started_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel();
    let engine_dl = engine.clone();
    let bytes_dl = bytes.clone();
    let transfer = tokio::spawn(async move {
        engine_dl
            .transfer_workshop_item_with(wid, false, None, |request, _, progress| async move {
                let _ = started_tx.send(());
                let _ = release_rx.await;
                stage_vpk(request, progress, &bytes_dl)
            })
            .await
    });

    started_rx.await.unwrap();
    let active_task = download_task(&engine, wid).unwrap();
    assert_eq!(active_task.status, TaskStatus::Running);

    // Clearing finished tasks mid-download removes `history-old` without touching `active_task`.
    assert_eq!(engine.clear_finished_tasks().unwrap(), 1);
    assert!(matches!(
        engine.clear_task(&active_task.id),
        Err(CoreError::Conflict(_))
    ));

    release_tx.send(()).unwrap();
    transfer.await.unwrap().unwrap();

    let final_tasks = engine.db().list_tasks().unwrap();
    assert_eq!(final_tasks.len(), 1);
    assert_eq!(final_tasks[0].id, active_task.id);
    assert_eq!(final_tasks[0].status, TaskStatus::Completed);
    assert_eq!(
        final_tasks[0].target_title.as_deref(),
        Some("In-Flight Campaign")
    );
}

#[tokio::test]
async fn check_workshop_dependencies_enriches_titles_and_hydrates_addon_summary() {
    let dir = tempdir().unwrap();
    let loading = dir.path().join("addons");
    let workshop = loading.join("workshop");
    fs::create_dir_all(&workshop).unwrap();

    let parent_wid = WorkshopId(900001);
    let dep1_wid = WorkshopId(900002);
    let dep2_wid = WorkshopId(900003);

    create_test_vpk(
        &workshop.join(format!("{parent_wid}.vpk")),
        "Campaign Main",
        "Mapper",
        true,
        Some("c_main_m1"),
        b"main-vpk",
    );

    let bridge = Arc::new(MockSteamBridge::new(true));
    bridge.insert_item(item_record(
        parent_wid.0,
        "Campaign Main",
        1_700_100_000,
        vec![dep1_wid.0, dep2_wid.0, dep1_wid.0],
    ));
    bridge.insert_item(item_record(
        dep1_wid.0,
        "Shared Textures Pack",
        1_700_090_000,
        vec![],
    ));
    bridge.insert_item(item_record(
        dep2_wid.0,
        "Shared Audio Pack",
        1_700_090_000,
        vec![],
    ));

    let remote_only_wid = WorkshopId(900099);
    bridge.insert_item(item_record(
        remote_only_wid.0,
        "Uninstalled Remote Campaign",
        1_700_110_000,
        vec![dep2_wid.0, dep1_wid.0],
    ));

    let events = Arc::new(RecordedEvents::default());
    let engine = make_engine_with_events(
        dir.path(),
        AppConfig {
            loading_dir: loading.to_str().unwrap().into(),
            workshop_dir: workshop.to_str().unwrap().into(),
            ..Default::default()
        },
        bridge,
        events.clone(),
    );

    let initial_scan = engine.scan().unwrap();
    assert_eq!(initial_scan.addons.len(), 1);
    assert!(initial_scan.addons[0].dependencies.is_empty());
    let _ = events.drain();

    // Checking an uninstalled remote Workshop item enriches and sorts deps without writing to DB or emitting SnapshotUpdated
    let remote_checked = engine
        .check_workshop_dependencies(remote_only_wid)
        .await
        .unwrap();
    assert!(remote_checked.authoritative);
    assert_eq!(remote_checked.dependencies.len(), 2);
    assert_eq!(remote_checked.dependencies[0].workshop_id, dep1_wid);
    assert_eq!(
        remote_checked.dependencies[0].title.as_deref(),
        Some("Shared Textures Pack")
    );
    assert!(!engine.db().has_workshop_snapshot(remote_only_wid).unwrap());
    assert!(events.drain().is_empty());

    let checked = engine
        .check_workshop_dependencies(parent_wid)
        .await
        .unwrap();
    assert_eq!(checked.workshop_id, parent_wid);
    assert!(checked.authoritative);
    assert_eq!(checked.dependencies.len(), 2);
    assert_eq!(checked.dependencies[0].workshop_id, dep1_wid);
    assert_eq!(
        checked.dependencies[0].title.as_deref(),
        Some("Shared Textures Pack")
    );
    assert_eq!(checked.dependencies[1].workshop_id, dep2_wid);
    assert_eq!(
        checked.dependencies[1].title.as_deref(),
        Some("Shared Audio Pack")
    );
    assert!(!events.drain().is_empty());

    let snapshot = engine.snapshot().unwrap();
    let parent_addon = snapshot
        .addons
        .iter()
        .find(|a| a.workshop_id == Some(parent_wid))
        .unwrap();
    assert_eq!(parent_addon.dependencies, checked.dependencies);

    // Offline fallback returns persisted dependencies from local DB when upstream is unavailable
    let offline_engine = make_engine(
        dir.path(),
        AppConfig {
            loading_dir: loading.to_str().unwrap().into(),
            workshop_dir: workshop.to_str().unwrap().into(),
            ..Default::default()
        },
        Arc::new(MockSteamBridge::new(false)),
    );
    let fallback = offline_engine
        .check_workshop_dependencies(parent_wid)
        .await
        .unwrap();
    assert!(fallback.authoritative);
    assert_eq!(fallback.dependencies, checked.dependencies);
}

#[tokio::test]
async fn download_workshop_item_emits_missing_dependencies_on_start_and_skips_installed_or_in_flight(
) {
    let dir = tempdir().unwrap();
    let loading = dir.path().join("addons");
    let workshop = loading.join("workshop");
    fs::create_dir_all(&workshop).unwrap();

    let parent_wid = WorkshopId(910001);
    let installed_dep_wid = WorkshopId(910002);
    let inflight_dep_wid = WorkshopId(910003);
    let missing_dep_wid = WorkshopId(910004);

    // Pre-install 910002 locally so it should NOT be reported as missing
    create_test_vpk(
        &workshop.join(format!("{installed_dep_wid}.vpk")),
        "Installed Base Assets",
        "Mapper",
        false,
        None,
        b"installed-vpk",
    );

    let fixture = dir.path().join("download_fixture.vpk");
    create_test_vpk(
        &fixture,
        "Campaign Part 1",
        "Mapper",
        true,
        Some("c_part1_m1"),
        b"part1-vpk",
    );
    let vpk_bytes = fs::read(&fixture).unwrap();

    let bridge = Arc::new(MockSteamBridge::new(true));
    let mut parent_record = item_record(
        parent_wid.0,
        "Campaign Part 1",
        1_700_200_000,
        vec![installed_dep_wid.0, inflight_dep_wid.0, missing_dep_wid.0],
    );
    parent_record.file_url = Some(format!("https://example.invalid/{parent_wid}.vpk"));
    parent_record.file_size = Some(vpk_bytes.len() as u64);
    bridge.insert_item(parent_record);

    let mut inflight_record = item_record(
        inflight_dep_wid.0,
        "Co-Downloading Part 2",
        1_700_200_000,
        vec![parent_wid.0],
    );
    inflight_record.file_url = Some(format!("https://example.invalid/{inflight_dep_wid}.vpk"));
    inflight_record.file_size = Some(vpk_bytes.len() as u64);
    bridge.insert_item(inflight_record);

    bridge.insert_item(item_record(
        installed_dep_wid.0,
        "Installed Base Assets",
        1_700_190_000,
        vec![],
    ));
    bridge.insert_item(item_record(
        missing_dep_wid.0,
        "Missing Music Pack",
        1_700_195_000,
        vec![],
    ));

    let events = Arc::new(RecordedEvents::default());
    let engine = Arc::new(make_engine_with_events(
        dir.path(),
        AppConfig {
            loading_dir: loading.to_str().unwrap().into(),
            workshop_dir: workshop.to_str().unwrap().into(),
            download_concurrency: 2,
            ..Default::default()
        },
        bridge,
        events.clone(),
    ));
    engine.scan().unwrap();
    let _ = events.drain();

    // Start 910003 download and hold it in-flight
    let (inflight_started_tx, inflight_started_rx) = oneshot::channel();
    let (inflight_release_tx, inflight_release_rx) = oneshot::channel();
    let engine_inflight = engine.clone();
    let bytes_inflight = vpk_bytes.clone();
    let inflight_task = tokio::spawn(async move {
        engine_inflight
            .transfer_workshop_item_with(
                inflight_dep_wid,
                false,
                None,
                |request, _, progress| async move {
                    let _ = inflight_started_tx.send(());
                    let _ = inflight_release_rx.await;
                    stage_vpk(request, progress, &bytes_inflight)
                },
            )
            .await
    });
    inflight_started_rx.await.unwrap();
    let _ = events.drain();

    // Start 910001 download and hold VPK transfer at 0% while dependency detection runs
    let (parent_started_tx, parent_started_rx) = oneshot::channel();
    let (parent_release_tx, parent_release_rx) = oneshot::channel();
    let engine_parent = engine.clone();
    let bytes_parent = vpk_bytes.clone();
    let parent_task = tokio::spawn(async move {
        engine_parent
            .transfer_workshop_item_with(
                parent_wid,
                false,
                None,
                |request, _, progress| async move {
                    let _ = parent_started_tx.send(());
                    let _ = parent_release_rx.await;
                    stage_vpk(request, progress, &bytes_parent)
                },
            )
            .await
    });
    parent_started_rx.await.unwrap();

    // MissingDependenciesDetected must fire immediately after download starts (before VPK finishes)
    let detected = timeout(Duration::from_secs(2), async {
        loop {
            for ev in events.drain() {
                if let CoreEvent::MissingDependenciesDetected {
                    parent_workshop_id,
                    parent_title,
                    dependencies,
                } = ev
                {
                    if parent_workshop_id == parent_wid {
                        return (parent_title, dependencies);
                    }
                }
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("expected MissingDependenciesDetected while download is still in flight");

    assert_eq!(detected.0.as_deref(), Some("Campaign Part 1"));
    assert_eq!(detected.1.len(), 1);
    assert_eq!(detected.1[0].workshop_id, missing_dep_wid);
    assert_eq!(detected.1[0].title.as_deref(), Some("Missing Music Pack"));

    parent_release_tx.send(()).unwrap();
    inflight_release_tx.send(()).unwrap();
    let summary = parent_task.await.unwrap().unwrap();
    inflight_task.await.unwrap().unwrap();

    assert_eq!(summary.dependencies.len(), 3);
    assert_eq!(
        summary
            .dependencies
            .iter()
            .find(|d| d.workshop_id == missing_dep_wid)
            .and_then(|d| d.title.as_deref()),
        Some("Missing Music Pack")
    );

    // Updating an existing item does NOT re-emit MissingDependenciesDetected
    let _ = events.drain();
    update_from_fixture(&engine, parent_wid, &vpk_bytes)
        .await
        .unwrap();
    assert!(!events
        .drain()
        .iter()
        .any(|ev| matches!(ev, CoreEvent::MissingDependenciesDetected { .. })));
}
