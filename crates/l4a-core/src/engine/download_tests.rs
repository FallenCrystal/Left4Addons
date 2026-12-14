use super::{L4aEngine, NullEventSink};
use crate::config::AppPaths;
use crate::db::LocalDb;
use crate::error::CoreError;
use crate::game::mock::{MockGameHookBridge, MockHookCall};
use crate::game::{DiscoveredGameProcess, GameInstanceManager};
use crate::steam::MockSteamBridge;
use crate::workshop::{
    DownloadProgress, DownloadRequest, DownloadResult, ProgressSink, WorkshopError,
};
use l4a_protocol::{
    AddonDirType, AddonId, AddonOperationOutcome, AddonSummary, AppConfig, BundleRecord, CoreEvent,
    FolderMode, GameInstanceState, TaskId, TaskKind, TaskRecord, TaskStatus, WorkshopId,
    WorkshopItemRecord,
};
use l4a_vpk::{inspect_dummy_vpk, DummyInspection};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tempfile::tempdir;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

#[path = "../../tests/support/mod.rs"]
mod support;

use support::{create_test_vpk, item_record, make_engine, EngineTestEnv};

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

fn fixture_vpk(path: &Path, title: &str, map_code: Option<&str>, payload: &[u8]) -> Vec<u8> {
    create_test_vpk(path, title, "Author", map_code.is_some(), map_code, payload);
    fs::read(path).unwrap()
}

fn downloadable_item(
    wid: WorkshopId,
    title: &str,
    ts: i64,
    deps: Vec<u64>,
    file_size: Option<u64>,
) -> WorkshopItemRecord {
    let mut rec = item_record(wid.0, title, ts, deps);
    rec.file_url = Some(format!("https://example.invalid/{wid}.vpk"));
    if let Some(size) = file_size {
        rec.file_size = Some(size);
    }
    rec
}

fn make_task(id: &str, kind: TaskKind, status: TaskStatus, target: &str) -> TaskRecord {
    let now = chrono::Utc::now();
    TaskRecord {
        id: TaskId(id.into()),
        kind,
        status,
        target_id: target.into(),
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
    }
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

    fn spawn(
        &self,
        engine: &Arc<L4aEngine>,
        wid: WorkshopId,
        update: bool,
    ) -> JoinHandle<Result<AddonSummary, CoreError>> {
        let (me, engine) = (self.clone(), engine.clone());
        tokio::spawn(async move { me.transfer(&engine, wid, update).await })
    }
}

async fn join_ok<T>(handle: JoinHandle<Result<T, CoreError>>) -> T {
    timeout(Duration::from_secs(5), handle)
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}

fn download_task(engine: &L4aEngine, wid: WorkshopId) -> Option<TaskRecord> {
    engine
        .db()
        .list_tasks()
        .unwrap()
        .into_iter()
        .find(|t| t.kind == TaskKind::Download && t.target_id == wid.to_string())
}

fn download_status(engine: &L4aEngine, wid: WorkshopId) -> Option<TaskStatus> {
    download_task(engine, wid).map(|t| t.status)
}

async fn wait_for_queued_download(engine: &L4aEngine, wid: WorkshopId) -> TaskRecord {
    timeout(Duration::from_secs(5), async {
        loop {
            if let Some(t) = download_task(engine, wid).filter(|t| t.status == TaskStatus::Queued) {
                return t;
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
async fn workshop_update_preserves_customization_and_links_and_rolls_back_on_error() {
    let env = EngineTestEnv::new(true).with_cfg(|c| c.enable_dummy_bypass = true);
    let wid = WorkshopId(880001);
    let dummy = env.workshop_dir.join(format!("{wid}.vpk"));
    let original_bytes = fixture_vpk(&dummy, "Old title", Some("old_map"), b"old contents");
    let aid = env.scan().addons[0].id.clone();

    assert_eq!(
        env.move_dir(&aid, AddonDirType::Loading).items[0].outcome,
        AddonOperationOutcome::Applied
    );
    let name = "Custom addon.vpk";
    assert_eq!(
        env.rename(&aid, name).items[0].outcome,
        AddonOperationOutcome::Applied
    );
    assert_eq!(
        env.toggle(&aid, false).items[0].outcome,
        AddonOperationOutcome::Applied
    );
    let destination = env.loading_dir.join(format!("{name}.disabled"));
    let dummy_before = fs::read(&dummy).unwrap();

    let mut legacy = env.db().get_addon(&aid).unwrap().unwrap();
    env.db().delete_addon_record(&aid).unwrap();
    legacy.id = AddonId("legacy-addon-id".into());
    legacy.local_time_updated = Some(1700000000);
    env.db().upsert_addon(&legacy).unwrap();
    let aid = legacy.id;
    let old_snapshot = item_record(wid.0, "Old remote metadata", 1700000001, vec![880002]);
    env.db()
        .upsert_workshop_snapshot(&old_snapshot, true)
        .unwrap();
    let original = env.db().get_addon(&aid).unwrap().unwrap();
    assert!(original.update_available);
    let bundle = env
        .engine()
        .create_manual_bundle("Manual bundle".into(), vec![aid.clone()])
        .unwrap();
    let folder = env.save_folder(
        Some("update-folder"),
        None,
        "Custom folder",
        FolderMode::Normal,
    );
    let folder = env
        .engine()
        .set_folder_addons(&folder.id, std::slice::from_ref(&aid))
        .unwrap();
    let profile = env.save_profile("update-profile", "Local profile", vec![aid.clone()]);

    let vpk = env.root.path().join("updated.vpk");
    let updated_bytes = fixture_vpk(&vpk, "New title", Some("new_map"), b"updated contents");
    let mut new_snapshot =
        downloadable_item(wid, "Updated remote metadata", 1700000002, vec![], None);
    new_snapshot.file_url = Some("https://example.invalid/updated.vpk".into());
    new_snapshot.preview_url = Some("https://example.com/updated.jpg".into());
    env.bridge.insert_item(new_snapshot.clone());

    assert!(matches!(
        update_from_fixture(env.engine(), wid, &dummy_before).await,
        Err(CoreError::Vpk(_))
    ));
    assert_eq!(fs::read(&destination).unwrap(), original_bytes);

    env.sql(
        "CREATE TRIGGER fail_completion BEFORE UPDATE ON tasks
         WHEN NEW.status = 'completed' BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
    );
    assert!(matches!(
        update_from_fixture(env.engine(), wid, &updated_bytes).await,
        Err(CoreError::Db(_))
    ));
    assert_eq!(fs::read(&destination).unwrap(), original_bytes);
    assert_eq!(fs::read(&dummy).unwrap(), dummy_before);
    assert_eq!(env.db().get_addon(&aid).unwrap().unwrap(), original);
    assert_eq!(
        env.db()
            .get_workshop_snapshot(wid)
            .unwrap()
            .unwrap()
            .time_updated,
        old_snapshot.time_updated
    );
    assert!(env
        .db()
        .list_tasks()
        .unwrap()
        .iter()
        .all(|t| t.status == TaskStatus::Failed));
    assert!(!env
        .events
        .drain()
        .iter()
        .any(|e| matches!(e, CoreEvent::DownloadProgress { percent: 100, .. })));
    env.sql("DROP TRIGGER fail_completion");

    let updated = update_from_fixture(env.engine(), wid, &updated_bytes)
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
    assert_eq!(fs::read(&destination).unwrap(), updated_bytes);
    assert!(!env.loading_dir.join(name).exists());
    assert_eq!(updated.content_hash.as_deref(), Some(content_hash.as_str()));
    assert_ne!(updated.content_hash, original.content_hash);
    assert_eq!((updated.file_size, updated.files_count), (file_size, 3));
    assert_eq!(updated.maps[0].code, "new_map");
    assert_eq!(updated.addon_info["addontitle"], "New title");
    assert_eq!(updated.cover_image, new_snapshot.preview_url);
    assert_eq!(
        (updated.local_time_updated, updated.remote_time_updated),
        (new_snapshot.time_updated, new_snapshot.time_updated)
    );
    assert!(!updated.update_available && updated.has_dummy_bypass);

    let DummyInspection::Dummy(meta) = inspect_dummy_vpk(&dummy) else {
        panic!("expected regenerated Dummy");
    };
    assert_eq!(
        (
            meta.schema_version,
            meta.workshop_id,
            meta.original_hash,
            meta.original_size,
            meta.original_time_updated
        ),
        (
            2,
            Some(wid),
            Some(content_hash),
            Some(file_size),
            new_snapshot.time_updated
        )
    );

    let snapshot = env.snap();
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
        env.db().get_workshop_snapshot(wid).unwrap().unwrap(),
        new_snapshot
    );
    let task = &snapshot.tasks[0];
    assert_eq!(
        (task.kind, task.status, task.progress_percent),
        (TaskKind::Download, TaskStatus::Completed, 100)
    );
    assert_eq!(
        task.target_title.as_deref(),
        Some("Updated remote metadata")
    );
    assert!(matches!(env.events.drain().as_slice(), [..,
        CoreEvent::DownloadProgress { task_id, workshop_id, title, downloaded, total: Some(total), percent: 100, .. },
        CoreEvent::SnapshotUpdated { external_change: false },
    ] if task_id == &task.id
        && *workshop_id == wid
        && title.as_deref() == Some("Updated remote metadata")
        && *downloaded == file_size
        && *total == file_size));
}

#[tokio::test]
async fn workshop_update_can_replace_an_addon_in_the_workshop_directory() {
    let env = EngineTestEnv::new(true).with_cfg(|c| {
        c.loading_dir.clear();
        c.enable_dummy_bypass = true;
    });
    let wid = WorkshopId(880003);
    let destination = env.workshop_dir.join(format!("{wid}.vpk.disabled"));
    create_test_vpk(
        &destination,
        "Old title",
        "Author",
        false,
        None,
        b"old contents",
    );
    let bytes = fixture_vpk(
        &env.root.path().join("replacement.vpk"),
        "New title",
        None,
        b"new contents",
    );

    let mut addon = env.scan().addons.remove(0);
    addon.cover_image = Some("old-cover.jpg".into());
    addon.local_time_updated = Some(1700000000);
    env.db().upsert_addon(&addon).unwrap();
    let mut item = item_record(wid.0, "Replacement", 1700000001, vec![]);
    item.preview_url = Some("https://example.com/old-cover.jpg".into());
    env.db().upsert_workshop_snapshot(&item, false).unwrap();
    item.time_updated = None;
    item.preview_url = None;
    item.file_url = Some("https://example.invalid/replacement.vpk".into());
    env.bridge.insert_item(item);
    assert!(matches!(
        env.engine().update_workshop_item(WorkshopId(880004)).await,
        Err(CoreError::NotFound(_))
    ));

    let updated = update_from_fixture(env.engine(), wid, &bytes)
        .await
        .unwrap();
    assert_eq!(updated.id, addon.id);
    assert_eq!(updated.primary_dir, Some(AddonDirType::Workshop));
    assert_eq!(updated.current_path.as_deref(), destination.to_str());
    assert!(!updated.enabled && !updated.has_dummy_bypass);
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    assert!(!env.workshop_dir.join(format!("{wid}.vpk")).exists());
    assert_eq!(
        (
            updated.local_time_updated,
            updated.remote_time_updated,
            updated.cover_image.clone()
        ),
        (None, None, None)
    );
    assert_eq!(env.snap().addons, vec![updated]);

    fs::remove_file(destination).unwrap();
    assert!(matches!(
        env.engine().update_workshop_item(wid).await,
        Err(CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn installs_and_updates_share_a_resizable_queue_with_queued_cancellation() {
    let env = EngineTestEnv::new(true).with_cfg(|c| {
        c.download_concurrency = 1;
        c.source_order = vec!["steamworks-sdk".into()];
    });
    let (install_id, update_id, cancelled_id, next_id) = (
        WorkshopId(890001),
        WorkshopId(890002),
        WorkshopId(890003),
        WorkshopId(890004),
    );
    env.vpk(&format!("{update_id}.vpk"), "Installed", None, b"old");
    let (fixture, mut requests) = GatedVpk::new(fixture_vpk(
        &env.root.path().join("download.vpk"),
        "Download",
        None,
        b"new",
    ));
    for wid in [install_id, update_id, next_id] {
        env.bridge
            .insert_item(downloadable_item(wid, "Download", 1700000000, vec![], None));
    }
    let engine = env.engine().clone();
    env.scan();
    env.db()
        .upsert_workshop_snapshot(
            &item_record(next_id.0, "Cached collection title", 1700000000, vec![]),
            true,
        )
        .unwrap();

    let first = fixture.spawn(&engine, install_id, false);
    let release_first = expect_vpk_request(&mut requests, install_id).await;
    assert_eq!(
        download_status(&engine, install_id),
        Some(TaskStatus::Running)
    );
    env.events.drain();
    let snapshot_updated = [CoreEvent::SnapshotUpdated {
        external_change: false,
    }];

    let update = fixture.spawn(&engine, update_id, true);
    wait_for_queued_download(&engine, update_id).await;
    assert_eq!(env.events.drain(), snapshot_updated);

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
    assert_eq!(env.events.drain(), snapshot_updated);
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
    assert_eq!(env.events.drain(), snapshot_updated);
    assert!(!engine.cancel_download(cancelled_id));
    assert!(requests.try_recv().is_err());

    env.save_cfg(|c| c.download_concurrency = 2);
    let release_update = expect_vpk_request(&mut requests, update_id).await;
    assert_eq!(
        download_status(&engine, update_id),
        Some(TaskStatus::Running)
    );
    assert!(matches!(env.events.drain().as_slice(), [
        CoreEvent::SnapshotUpdated { external_change: false },
        CoreEvent::DownloadProgress { workshop_id, .. },
    ] if *workshop_id == update_id));

    env.save_cfg(|c| c.download_concurrency = 1);
    let next = fixture.spawn(&engine, next_id, false);
    let queued = wait_for_queued_download(&engine, next_id).await;
    assert_eq!(
        queued.target_title.as_deref(),
        Some("Cached collection title")
    );
    assert_eq!(env.events.drain(), snapshot_updated);
    release_first.send(()).unwrap();
    join_ok(first).await;
    assert!(timeout(Duration::from_millis(50), requests.recv())
        .await
        .is_err());
    assert_eq!(download_status(&engine, next_id), Some(TaskStatus::Queued));

    release_update.send(()).unwrap();
    join_ok(update).await;
    expect_vpk_request(&mut requests, next_id)
        .await
        .send(())
        .unwrap();
    join_ok(next).await;
    for wid in [install_id, update_id, next_id] {
        assert_eq!(download_status(&engine, wid), Some(TaskStatus::Completed));
    }
}

#[tokio::test]
async fn workshop_update_detects_a_rename_during_transfer() {
    let env = EngineTestEnv::new(true);
    let wid = WorkshopId(890005);
    let path = env.vpk(&format!("{wid}.vpk"), "Installed", None, b"old");
    let original = fs::read(&path).unwrap();
    let (fixture, mut requests) = GatedVpk::new(fixture_vpk(
        &env.root.path().join("download.vpk"),
        "Update",
        None,
        b"new",
    ));
    env.bridge
        .insert_item(downloadable_item(wid, "Update", 1700000000, vec![], None));
    let engine = env.engine().clone();
    let aid = env.scan().addons[0].id.clone();

    let update = fixture.spawn(&engine, wid, true);
    let release = expect_vpk_request(&mut requests, wid).await;
    assert_eq!(
        env.rename(&aid, "New local name.vpk").items[0].outcome,
        AddonOperationOutcome::Applied
    );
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
        fs::read(env.loading_dir.join("New local name.vpk")).unwrap(),
        original
    );
    assert!(env.db().get_workshop_snapshot(wid).unwrap().is_none());
    assert_eq!(download_status(&engine, wid), Some(TaskStatus::Failed));
}

#[tokio::test]
async fn a_completed_workshop_download_uses_the_installation_selected_during_transfer() {
    let root = tempdir().unwrap();
    let (original_game, selected_game) = (
        root.path().join("original-game"),
        root.path().join("selected-game"),
    );
    for game in [&original_game, &selected_game] {
        fs::create_dir_all(game.join("left4dead2")).unwrap();
        fs::write(game.join("left4dead2.exe"), b"fake executable").unwrap();
    }
    let loading = root.path().join("addons");
    let workshop = loading.join("workshop");
    fs::create_dir_all(&workshop).unwrap();
    let wid = WorkshopId(890006);
    let (fixture, mut requests) = GatedVpk::new(fixture_vpk(
        &root.path().join("fixture.vpk"),
        "Downloaded Skin",
        None,
        b"skin",
    ));
    let steam = Arc::new(MockSteamBridge::new(true));
    steam.insert_item(downloadable_item(
        wid,
        "Downloaded Skin",
        1700000000,
        vec![],
        None,
    ));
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
    let download = fixture.spawn(&engine, wid, false);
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

    let path = join_ok(download).await.current_path.unwrap();
    assert!(hook.calls().iter().any(|c| matches!(c, MockHookCall::ApplyHotplug { pid: 5512, mount_vpks, .. } if mount_vpks.contains(&path))));
}

#[tokio::test]
async fn download_migrates_legacy_tasks_table_and_emits_title_in_progress() {
    let dir = tempdir().unwrap();
    let loading = dir.path().join("addons");
    fs::create_dir(&loading).unwrap();

    // Seed an older SQLite database whose `tasks` table lacks `target_title`.
    let db_path = AppPaths::from_runtime_dir(dir.path().join("runtime")).db_path;
    fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    rusqlite::Connection::open(&db_path)
        .unwrap()
        .execute_batch(
            r#"CREATE TABLE tasks (
                id TEXT PRIMARY KEY, kind TEXT NOT NULL, status TEXT NOT NULL, target_id TEXT NOT NULL,
                progress_percent INTEGER NOT NULL DEFAULT 0, message TEXT, error TEXT,
                created_at TEXT NOT NULL, updated_at TEXT NOT NULL
            );
            INSERT INTO tasks (id, kind, status, target_id, progress_percent, message, error, created_at, updated_at)
            VALUES ('legacy-1', 'download', 'completed', '111222', 100, '下载完成', NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:01:00Z');"#,
        )
        .unwrap();

    let wid = WorkshopId(890006);
    let bytes = fixture_vpk(
        &dir.path().join("campaign.vpk"),
        "Dark Carnival Remix",
        None,
        b"vpk",
    );
    let bridge = Arc::new(MockSteamBridge::new(true));
    bridge.insert_item(downloadable_item(
        wid,
        "Dark Carnival Remix",
        1700000100,
        vec![],
        Some(bytes.len() as u64),
    ));
    let events = Arc::new(support::RecordedEvents::default());
    let engine = support::make_engine_with_events(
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
    assert_eq!(
        tasks
            .iter()
            .find(|t| t.target_id == wid.to_string())
            .unwrap()
            .target_title
            .as_deref(),
        Some("Dark Carnival Remix")
    );
    assert_eq!(
        tasks
            .iter()
            .find(|t| t.id.as_str() == "legacy-1")
            .unwrap()
            .target_title,
        None
    );

    let progress_events: Vec<_> = events
        .drain()
        .into_iter()
        .filter(|e| matches!(e, CoreEvent::DownloadProgress { .. }))
        .collect();
    assert!(progress_events.len() >= 2);
    assert!(progress_events.iter().all(|ev| matches!(
        ev,
        CoreEvent::DownloadProgress { title: Some(title), .. } if title == "Dark Carnival Remix"
    )));
}

#[test]
fn clear_task_and_clear_finished_tasks_preserve_active_entries() {
    let env = EngineTestEnv::new(false);
    for (id, status) in [
        ("done-1", TaskStatus::Completed),
        ("fail-1", TaskStatus::Failed),
        ("cancel-1", TaskStatus::Cancelled),
        ("run-1", TaskStatus::Running),
        ("queue-1", TaskStatus::Queued),
    ] {
        env.db()
            .save_task(&make_task(
                id,
                TaskKind::Download,
                status,
                &format!("wid-{id}"),
            ))
            .unwrap();
    }
    env.events.drain();

    assert!(matches!(
        env.engine().clear_task(&TaskId("   ".into())),
        Err(CoreError::InvalidInput(_))
    ));
    assert!(matches!(
        env.engine().clear_task(&TaskId("run-1".into())),
        Err(CoreError::Conflict(_))
    ));
    assert!(matches!(
        env.engine().clear_task(&TaskId("queue-1".into())),
        Err(CoreError::Conflict(_))
    ));
    assert!(env.events.drain().is_empty());

    assert!(env.engine().clear_task(&TaskId("done-1".into())).unwrap());
    assert_eq!(env.events.drain().len(), 1);
    assert!(!env.engine().clear_task(&TaskId("done-1".into())).unwrap());
    assert!(env.events.drain().is_empty());

    assert_eq!(env.engine().clear_finished_tasks().unwrap(), 2);
    assert_eq!(env.events.drain().len(), 1);

    let remaining_ids: Vec<String> = env
        .db()
        .list_tasks()
        .unwrap()
        .into_iter()
        .map(|t| t.id.0)
        .collect();
    assert_eq!(remaining_ids.len(), 2);
    assert!(remaining_ids.contains(&"run-1".into()) && remaining_ids.contains(&"queue-1".into()));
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
        db.save_task(&make_task(id, TaskKind::Download, status, "12345"))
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
    let env = EngineTestEnv::new(true);
    let wid = WorkshopId(890099);
    let bytes = fixture_vpk(
        &env.root.path().join("active.vpk"),
        "In-Flight Campaign",
        None,
        b"vpk-data",
    );
    env.bridge.insert_item(downloadable_item(
        wid,
        "In-Flight Campaign",
        1700000200,
        vec![],
        Some(bytes.len() as u64),
    ));
    let engine = env.engine().clone();
    env.db()
        .save_task(&make_task(
            "history-old",
            TaskKind::Sync,
            TaskStatus::Completed,
            "workshop-sync",
        ))
        .unwrap();

    let (fixture, mut requests) = GatedVpk::new(bytes);
    let transfer = fixture.spawn(&engine, wid, false);
    let release_tx = expect_vpk_request(&mut requests, wid).await;
    let active_task = download_task(&engine, wid).unwrap();
    assert_eq!(active_task.status, TaskStatus::Running);

    // Clearing finished tasks mid-download removes `history-old` without touching `active_task`.
    assert_eq!(engine.clear_finished_tasks().unwrap(), 1);
    assert!(matches!(
        engine.clear_task(&active_task.id),
        Err(CoreError::Conflict(_))
    ));

    release_tx.send(()).unwrap();
    join_ok(transfer).await;
    let final_tasks = engine.db().list_tasks().unwrap();
    assert_eq!(final_tasks.len(), 1);
    assert_eq!(
        (&final_tasks[0].id, final_tasks[0].status),
        (&active_task.id, TaskStatus::Completed)
    );
    assert_eq!(
        final_tasks[0].target_title.as_deref(),
        Some("In-Flight Campaign")
    );
}

#[tokio::test]
async fn check_workshop_dependencies_enriches_titles_and_hydrates_addon_summary() {
    let env = EngineTestEnv::new(true);
    let (parent_wid, dep1_wid, dep2_wid, remote_only_wid) = (
        WorkshopId(900001),
        WorkshopId(900002),
        WorkshopId(900003),
        WorkshopId(900099),
    );
    env.ws_vpk(
        &format!("{parent_wid}.vpk"),
        "Campaign Main",
        Some("c_main_m1"),
        b"main-vpk",
    );
    env.insert_item(
        parent_wid.0,
        "Campaign Main",
        1_700_100_000,
        vec![dep1_wid.0, dep2_wid.0, dep1_wid.0],
    );
    env.insert_item(dep1_wid.0, "Shared Textures Pack", 1_700_090_000, vec![]);
    env.insert_item(dep2_wid.0, "Shared Audio Pack", 1_700_090_000, vec![]);
    env.insert_item(
        remote_only_wid.0,
        "Uninstalled Remote Campaign",
        1_700_110_000,
        vec![dep2_wid.0, dep1_wid.0],
    );

    let initial_scan = env.scan();
    assert_eq!(initial_scan.addons.len(), 1);
    assert!(initial_scan.addons[0].dependencies.is_empty());
    let _ = env.events.drain();

    // Checking an uninstalled remote Workshop item enriches and sorts deps without writing to DB or emitting SnapshotUpdated
    let remote_checked = env
        .engine()
        .check_workshop_dependencies(remote_only_wid)
        .await
        .unwrap();
    assert!(remote_checked.authoritative && remote_checked.dependencies.len() == 2);
    assert_eq!(remote_checked.dependencies[0].workshop_id, dep1_wid);
    assert_eq!(
        remote_checked.dependencies[0].title.as_deref(),
        Some("Shared Textures Pack")
    );
    assert!(!env.db().has_workshop_snapshot(remote_only_wid).unwrap());
    assert!(env.events.drain().is_empty());

    let checked = env
        .engine()
        .check_workshop_dependencies(parent_wid)
        .await
        .unwrap();
    assert_eq!(checked.workshop_id, parent_wid);
    assert!(checked.authoritative && checked.dependencies.len() == 2);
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
    assert!(!env.events.drain().is_empty());

    assert_eq!(
        env.addon_by_wid(parent_wid.0).dependencies,
        checked.dependencies
    );

    // Offline fallback returns persisted dependencies from local DB when upstream is unavailable
    let offline_engine = make_engine(
        env.root.path(),
        env.cfg.clone(),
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
    let env = EngineTestEnv::new(true).with_cfg(|c| c.download_concurrency = 2);
    let (parent_wid, installed_dep_wid, inflight_dep_wid, missing_dep_wid) = (
        WorkshopId(910001),
        WorkshopId(910002),
        WorkshopId(910003),
        WorkshopId(910004),
    );

    // Pre-install 910002 locally so it should NOT be reported as missing
    env.ws_vpk(
        &format!("{installed_dep_wid}.vpk"),
        "Installed Base Assets",
        None,
        b"installed-vpk",
    );
    let vpk_bytes = fixture_vpk(
        &env.root.path().join("download_fixture.vpk"),
        "Campaign Part 1",
        Some("c_part1_m1"),
        b"part1-vpk",
    );
    let size = Some(vpk_bytes.len() as u64);

    env.bridge.insert_item(downloadable_item(
        parent_wid,
        "Campaign Part 1",
        1_700_200_000,
        vec![installed_dep_wid.0, inflight_dep_wid.0, missing_dep_wid.0],
        size,
    ));
    env.bridge.insert_item(downloadable_item(
        inflight_dep_wid,
        "Co-Downloading Part 2",
        1_700_200_000,
        vec![parent_wid.0],
        size,
    ));
    env.insert_item(
        installed_dep_wid.0,
        "Installed Base Assets",
        1_700_190_000,
        vec![],
    );
    env.insert_item(
        missing_dep_wid.0,
        "Missing Music Pack",
        1_700_195_000,
        vec![],
    );

    let engine = env.engine().clone();
    env.scan();
    let _ = env.events.drain();

    let (fixture, mut requests) = GatedVpk::new(vpk_bytes.clone());
    // Start 910003 download and hold it in-flight
    let inflight_task = fixture.spawn(&engine, inflight_dep_wid, false);
    let inflight_release = expect_vpk_request(&mut requests, inflight_dep_wid).await;
    let _ = env.events.drain();

    // Start 910001 download and hold VPK transfer at 0% while dependency detection runs
    let parent_task = fixture.spawn(&engine, parent_wid, false);
    let parent_release = expect_vpk_request(&mut requests, parent_wid).await;

    // MissingDependenciesDetected must fire immediately after download starts (before VPK finishes)
    let detected = timeout(Duration::from_secs(2), async {
        loop {
            for ev in env.events.drain() {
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

    parent_release.send(()).unwrap();
    inflight_release.send(()).unwrap();
    let summary = join_ok(parent_task).await;
    join_ok(inflight_task).await;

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
    let _ = env.events.drain();
    update_from_fixture(&engine, parent_wid, &vpk_bytes)
        .await
        .unwrap();
    assert!(!env
        .events
        .drain()
        .iter()
        .any(|ev| matches!(ev, CoreEvent::MissingDependenciesDetected { .. })));
}
