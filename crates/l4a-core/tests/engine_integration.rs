mod support;

use axum::{
    http::HeaderValue,
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use l4a_core::db::LocalDb;
use l4a_core::mirror::MirrorRouter;
use l4a_core::steam::{MockSteamBridge, SubscribedItemInfo};
use l4a_core::workshop::{
    SourceRoutingPolicy, SteamBridgeProvider, SteamWebApiProvider, WorkshopError, WorkshopResolver,
};
use l4a_core::{AppPaths, CoreError, L4aEngine, NullEventSink};
use l4a_protocol::{
    AddonDirType, AddonId, AddonNamePreference, AddonOperationOutcome, AppConfig,
    BatchItemsRequest, BatchItemsResponse, BundleKind, CoreEvent, DesktopError, DesktopErrorCode,
    FolderDeletePolicy, FolderMode, GameUpdateDummyPolicy, InstallState, IssueId, MetadataSource,
    ProfileId, ReconcileAction, ReconcileBatchItem, ReconcileIssueKind, RenameRuleConfig,
    SearchQuery, SearchResponse, TaskStatus, WorkshopCollectionRecord, WorkshopFetchOutcome,
    WorkshopId, WorkshopItemRecord, WorkshopItemStatus,
};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, SystemTime};
use tempfile::tempdir;
use tokio::sync::Notify;

use support::{
    create_test_vpk, item_record, make_engine, minimal_jpeg, minimal_png, serve_bytes,
    start_router, write_vpk_entries, EngineTestEnv,
};

fn ws_id(id: u64) -> AddonId {
    AddonId::from_workshop_id(WorkshopId(id))
}

fn collection_record(id: WorkshopId, title: &str, children: Vec<u64>) -> WorkshopCollectionRecord {
    WorkshopCollectionRecord {
        collection_id: id,
        status: WorkshopItemStatus::Active,
        title: Some(title.into()),
        description: None,
        preview_url: None,
        child_ids: children.into_iter().map(WorkshopId).collect(),
        items: vec![],
        source: MetadataSource::SteamworksSdk,
        fetched_at: Utc::now(),
    }
}

async fn serve_catalog_items(items: Arc<Mutex<Vec<WorkshopItemRecord>>>) -> String {
    start_router(Router::new().route(
        "/api/v1/items/batch",
        post(move |Json(batch): Json<BatchItemsRequest>| async move {
            Json(BatchItemsResponse {
                items: items
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|item| batch.ids.contains(&item.workshop_id))
                    .cloned()
                    .collect(),
                missing_ids: Vec::new(),
            })
        }),
    ))
    .await
}

fn assert_code(outcome: &AddonOperationOutcome, expected: DesktopErrorCode) {
    assert!(matches!(
        outcome,
        AddonOperationOutcome::Failed { error: DesktopError { code, .. } } if *code == expected
    ));
}

async fn hydrate(env: &EngineTestEnv) -> usize {
    env.engine()
        .hydrate_missing_workshop_metadata()
        .await
        .unwrap()
}

async fn fetch_cover(env: &EngineTestEnv, url: &str) -> (String, Vec<u8>) {
    env.engine().fetch_workshop_cover(url).await.unwrap()
}

fn make_web_api_engine(
    root: &Path,
    loading: &Path,
    base_url: String,
    mirror: Arc<MirrorRouter>,
    bridge: Option<Arc<MockSteamBridge>>,
) -> L4aEngine {
    let mut providers: Vec<Arc<dyn l4a_core::workshop::WorkshopProvider>> = Vec::new();
    if let Some(b) = bridge.as_ref() {
        providers.push(Arc::new(SteamBridgeProvider::new(b.clone())));
    }
    let bridge = bridge.unwrap_or_else(|| Arc::new(MockSteamBridge::new(false)));
    providers.push(Arc::new(SteamWebApiProvider::with_base_url(
        base_url,
        mirror.clone(),
    )));
    let resolver = Arc::new(WorkshopResolver::new(
        providers,
        SourceRoutingPolicy::default(),
    ));
    L4aEngine::with_dependencies(
        AppPaths::from_runtime_dir(root.join("runtime")),
        Arc::new(LocalDb::open_in_memory().unwrap()),
        AppConfig {
            loading_dir: loading.to_string_lossy().into_owned(),
            https_only: false,
            max_download_retries: 0,
            ..Default::default()
        },
        mirror,
        bridge,
        resolver,
        Arc::new(NullEventSink),
    )
    .unwrap()
}

#[test]
fn concurrent_opens_migrate_legacy_task_titles() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("legacy.db");
    drop(LocalDb::open(&db_path).unwrap());
    rusqlite::Connection::open(&db_path)
        .unwrap()
        .execute_batch("ALTER TABLE tasks DROP COLUMN target_title")
        .unwrap();

    let workers = 8;
    let start = Barrier::new(workers);
    std::thread::scope(|scope| {
        let openers: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    assert!(LocalDb::open(&db_path)
                        .unwrap()
                        .list_tasks()
                        .unwrap()
                        .is_empty());
                })
            })
            .collect();
        for opener in openers {
            opener.join().unwrap();
        }
    });
}

#[test]
fn metadata_cache_migration_reparses_an_unchanged_vpk_once() {
    let env = EngineTestEnv::new(false);
    env.vpk("local.vpk", "Correct title", None, b"v1");
    let engine = env.reopen_engine();
    let id = engine.scan().unwrap().addons[0].id.clone();
    let folder = env.save_folder(
        Some("migration-test"),
        None,
        "My folder",
        FolderMode::Normal,
    );
    let folder = engine
        .set_folder_addons(&folder.id, std::slice::from_ref(&id))
        .unwrap();
    drop(engine);

    env.sql(
        r#"DELETE FROM schema_migrations WHERE version = 2;
           UPDATE addons SET title = 'Cached title', addon_info_json = '{"vltava":"bad field"}';"#,
    );

    let engine = env.reopen_engine();
    assert!(engine.db().list_physical_files().unwrap().is_empty());
    let before_scan = engine.snapshot().unwrap();
    assert_eq!(before_scan.addons[0].title, "Cached title");
    assert_eq!(before_scan.folders, vec![folder.clone()]);
    let after_scan = engine.scan().unwrap();
    assert_eq!(after_scan.addons[0].id, id);
    assert_eq!(after_scan.addons[0].title, "Correct title");
    assert_eq!(after_scan.folders, vec![folder]);
    drop(engine);

    assert_eq!(
        env.reopen_engine()
            .db()
            .list_physical_files()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn reconcile_batch_reports_partial_failure_and_emits_one_update() {
    let env = EngineTestEnv::new(false).with_cfg(|c| c.enable_dummy_bypass = true);
    for file in ["123456.vpk", "234567.vpk"] {
        env.ws_vpk(file, file, None, b"v1");
    }
    let snapshot = env.scan();
    assert_eq!(snapshot.open_issues.len(), 2);
    env.events.drain();
    let items = [
        ReconcileBatchItem {
            issue_id: snapshot.open_issues[0].id.clone(),
            action: ReconcileAction::Ignore,
        },
        ReconcileBatchItem {
            issue_id: IssueId("stale".into()),
            action: ReconcileAction::Ignore,
        },
        ReconcileBatchItem {
            issue_id: snapshot.open_issues[1].id.clone(),
            action: ReconcileAction::LeaveInWorkshop,
        },
    ];
    let report = env.engine().resolve_issues_batch(&items).unwrap();
    assert_eq!(report.items.len(), items.len());
    for (result, item) in report.items.iter().zip(&items) {
        assert_eq!(
            (&result.issue_id, result.action),
            (&item.issue_id, item.action)
        );
    }
    for i in [0, 2] {
        assert!(report.items[i].ok && report.items[i].error.is_none());
    }
    assert!(!report.items[1].ok);
    assert_eq!(
        report.items[1].error.as_ref().unwrap().code,
        DesktopErrorCode::Conflict
    );
    assert!(report.snapshot.open_issues.is_empty());
    assert_eq!(
        env.events.drain(),
        vec![CoreEvent::SnapshotUpdated {
            external_change: false
        }]
    );
    assert!(env.scan().open_issues.is_empty());
}

#[tokio::test]
async fn scan_rename_preserves_workshop_identity_and_map_search_works() {
    let env = EngineTestEnv::new(false);
    env.ws_vpk(
        "123456789.vpk",
        "Urban Flight",
        Some("uf_m1_airport"),
        b"v1",
    );

    let snap = env.scan();
    assert_eq!(snap.addons.len(), 1);
    let aid = snap.addons[0].id.clone();
    assert_eq!(snap.addons[0].workshop_id, Some(WorkshopId(123456789)));

    // Direct rename inside workshop/ is refused to avoid Steam redownload
    assert_code(
        &env.rename(&aid, "Illegal Workshop Rename.vpk").items[0].outcome,
        DesktopErrorCode::Conflict,
    );

    // Move to loading/ then rename without workshop ID prefix -> rescan keeps workshop_id!
    env.move_dir(&aid, AddonDirType::Loading);
    assert_eq!(
        env.rename(&aid, "本地模组.vpk").items[0].outcome,
        AddonOperationOutcome::Applied
    );
    assert_eq!(
        env.snap().addons[0].current_file_name.as_deref(),
        Some("本地模组.vpk")
    );

    let rescanned = env.scan();
    assert_eq!(rescanned.addons.len(), 1);
    assert_eq!(rescanned.addons[0].id, aid);
    assert_eq!(rescanned.addons[0].workshop_id, Some(WorkshopId(123456789)));
    assert_eq!(env.engine().search_by_map_code("uf_m1").unwrap().len(), 1);
}

#[tokio::test]
async fn dummy_bypass_v2_reconciles_game_update_overwrite_and_auto_downloads() {
    let env = EngineTestEnv::new(false).with_cfg(|c| {
        c.enable_dummy_bypass = true;
        c.game_update_dummy_policy = GameUpdateDummyPolicy::Ask;
    });
    env.ws_vpk(
        "888001.vpk",
        "Dead Center Mod",
        Some("dc_mod_1"),
        b"original-bytes-v1",
    );
    env.scan();

    let aid = ws_id(888001);
    // User moves addon to loading/, renames it, disables it, and places it in a custom group.
    env.move_dir(&aid, AddonDirType::Loading);
    env.rename(&aid, "My Favorite Campaign.vpk");
    env.toggle(&aid, false);
    let coop_folder = env.save_folder(Some("fld_coop"), None, "Coop Nights", FolderMode::Normal);
    env.engine()
        .set_folder_addons(&coop_folder.id, std::slice::from_ref(&aid))
        .unwrap();

    let snap = env.scan();
    assert!(snap.open_issues.is_empty() && snap.addons[0].has_dummy_bypass);

    // 1. Simulate L4D2 overwriting workshop/888001.vpk with a newer real VPK update!
    env.ws_vpk(
        "888001.vpk",
        "Dead Center Mod",
        Some("dc_mod_1"),
        b"updated-bytes-v2-from-steam",
    );
    env.scan();
    let issue = env.issue_id(ReconcileIssueKind::DummyOverwrittenByGameUpdate);

    // Resolve via AdoptWorkshopUpdate -> keeps custom filename & disabled state, updates content, regenerates v2 dummy!
    let resolved = env.resolve(&issue, ReconcileAction::AdoptWorkshopUpdate);
    assert!(
        resolved.open_issues.is_empty(),
        "unexpected: {:?}",
        resolved.open_issues
    );
    assert_eq!(
        resolved.addons[0].current_file_name.as_deref(),
        Some("My Favorite Campaign.vpk")
    );
    assert!(!resolved.addons[0].enabled && resolved.addons[0].has_dummy_bypass);
    assert_eq!(resolved.folders[0].addon_ids, vec![aid]);
    assert!(env
        .loading_dir
        .join("My Favorite Campaign.vpk.disabled")
        .exists());

    // 2. Simulate L4D2 auto-downloading a brand-new workshop item 999002.vpk
    env.ws_vpk("999002.vpk", "Auto Downloaded Skin", None, b"skin-bytes");
    env.scan();
    let auto_issue = env.issue_id(ReconcileIssueKind::NewWorkshopAutoDownload);
    let snap3 = env.resolve(&auto_issue, ReconcileAction::ImportToLoadingAndCreateDummy);
    assert!(snap3.open_issues.is_empty());
    let imported = snap3
        .addons
        .iter()
        .find(|a| a.workshop_id == Some(WorkshopId(999002)))
        .unwrap();
    assert_eq!(imported.primary_dir, Some(AddonDirType::Loading));
    assert!(imported.has_dummy_bypass);

    // 3. Delete loading/ file for 999002 externally -> OrphanDummy detected & cleaned up
    std::fs::remove_file(imported.current_path.as_ref().unwrap()).unwrap();
    env.scan();
    let orphan_issue = env.issue_id(ReconcileIssueKind::OrphanDummy);
    let snap5 = env.resolve(&orphan_issue, ReconcileAction::RemoveOrphanDummy);
    assert!(!env.workshop_dir.join("999002.vpk").exists());
    assert!(snap5.open_issues.is_empty());
}

#[tokio::test]
async fn lifecycle_sync_detects_updates_upstream_removal_and_multi_parent_obsolete_deps() {
    let env = EngineTestEnv::new(true);
    // Installed addons: ParentA (100), ParentB (101), DepX (200), DepY (201), RemovedMap (300)
    let items = [
        (100u64, "Parent A", true, b"a" as &[u8], vec![200, 201]),
        (101, "Parent B", true, b"b", vec![201]),
        (200, "Shared Texture X", false, b"x", vec![]),
        (201, "Shared Model Y", false, b"y", vec![]),
        (300, "Soon Removed", true, b"r", vec![]),
    ];
    for (wid, title, camp, bytes, deps) in &items {
        create_test_vpk(
            &env.loading_dir.join(format!("{wid}.vpk")),
            title,
            "Auth",
            *camp,
            None,
            bytes,
        );
        env.insert_item(*wid, title, 1000, deps.clone());
    }
    env.scan();

    // Sync #1: ParentA depends on X(200) & Y(201); ParentB depends on Y(201); RemovedMap is Active.
    assert_eq!(env.engine().sync_workshop().await.unwrap().checked_items, 5);
    // Align local timestamps to simulate user already up-to-date on v1000
    for (wid, ..) in &items {
        env.db()
            .update_addon_local_timestamp(&ws_id(*wid), Some(1000))
            .unwrap();
    }

    // Sync #2:
    // - ParentA updates to ts=2000, removes BOTH DepX(200) & DepY(201), adds DepZ(202)!
    // - ParentB still depends on DepY(201)!
    // - Item 300 is removed from Workshop!
    env.insert_item(100, "Parent A", 2000, vec![202]);
    env.bridge.insert_outcome(WorkshopFetchOutcome::Removed {
        workshop_id: WorkshopId(300),
        source: MetadataSource::SteamWebApi,
        observed_at: Utc::now(),
        reason: Some("deleted by author".into()),
    });

    let r2 = env.engine().sync_workshop().await.unwrap();
    assert_eq!(r2.updates_available.len(), 1);
    assert_eq!(r2.updates_available[0].workshop_id, WorkshopId(100));
    assert_eq!(r2.removed_upstream.len(), 1);
    assert_eq!(r2.removed_upstream[0].workshop_id, WorkshopId(300));
    assert!(
        r2.removed_upstream[0].local_file_preserved && env.loading_dir.join("300.vpk").exists()
    );

    assert_eq!(r2.dependency_diffs.len(), 1);
    assert_eq!(
        r2.dependency_diffs[0].added_dependencies,
        vec![WorkshopId(202)]
    );
    assert_eq!(
        r2.dependency_diffs[0].removed_dependencies,
        vec![WorkshopId(200), WorkshopId(201)]
    );

    // DepX(200) has 0 remaining parents -> can_safely_remove = true!
    // DepY(201) is STILL required by ParentB(101) -> can_safely_remove = false!
    let x_hint = r2
        .obsolete_dependencies
        .iter()
        .find(|h| h.dependency_workshop_id == WorkshopId(200))
        .unwrap();
    assert!(x_hint.can_safely_remove);
    let y_hint = r2
        .obsolete_dependencies
        .iter()
        .find(|h| h.dependency_workshop_id == WorkshopId(201))
        .unwrap();
    assert!(!y_hint.can_safely_remove);
    assert_eq!(y_hint.remaining_active_parents, vec![WorkshopId(101)]);
}

#[tokio::test]
async fn grouping_bundles_locked_collections_and_profiles_work_cleanly() {
    let env = EngineTestEnv::new(true);
    for (file, title, auth, map, bytes) in [
        (
            "p1.vpk",
            "Yama Part 1",
            "AuthorZ",
            Some("yama_m1"),
            b"p1" as &[u8],
        ),
        ("p2.vpk", "Yama Part 2", "AuthorZ", Some("yama_m2"), b"p2"),
        ("w1.vpk", "AK47 Skin", "AuthorW", None, b"w1"),
        ("s1.vpk", "Zoey Model Part 1", "AuthorS", None, b"s1"),
        ("s2.vpk", "Zoey Model Part 2", "AuthorS", None, b"s2"),
    ] {
        create_test_vpk(
            &env.loading_dir.join(file),
            title,
            auth,
            map.is_some(),
            map,
            bytes,
        );
    }
    let col_id = WorkshopId(55555);
    env.bridge
        .insert_collection(collection_record(col_id, "Friday Pack", vec![7001, 7002]));

    let snap = env.scan();
    let (p1_id, p2_id, w1_id) = (
        env.addon_id_by_title("Yama Part 1"),
        env.addon_id_by_title("Yama Part 2"),
        env.addon_id_by_title("AK47 Skin"),
    );

    // scan() automatically builds the campaign bundle for Yama (clean name "Yama", ordered parts)
    // and ignores non-campaign Zoey Model Part 1/2!
    assert_eq!(snap.bundles.len(), 1);
    assert_eq!(snap.bundles[0].name, "Yama");
    assert_eq!(
        snap.bundles[0].member_addon_ids,
        vec![p1_id.clone(), p2_id.clone()]
    );
    assert_eq!(snap.bundles[0].maps.len(), 2);

    let bundles = env.engine().rebuild_bundles().unwrap();
    assert_eq!((bundles.len(), bundles[0].maps.len()), (1, 2));

    // Lock the bundle and verify rebuilding does not overwrite it
    env.engine()
        .set_bundle_locked(&bundles[0].id, true)
        .unwrap();
    let rebuilt_again = env.engine().rebuild_bundles().unwrap();
    assert_eq!(rebuilt_again.len(), 1);
    assert!(rebuilt_again[0].locked);

    // Nested folder tree: parent Campaigns folder + child Single-select folder containing a multi-part bundle + standalone addon
    let campaigns_root =
        env.save_folder(Some("f_campaigns"), None, "Campaigns", FolderMode::Normal);
    let skins_single = env.save_folder(
        Some("f_skins_single"),
        Some(&campaigns_root.id),
        "Active Skins",
        FolderMode::Single,
    );
    // Cycle prevention: moving root under its own child must fail
    assert!(env
        .engine()
        .move_folder(&campaigns_root.id, Some(&skins_single.id), None)
        .is_err());

    env.engine()
        .move_addons_to_folder(&[p1_id.clone(), p2_id.clone()], Some(&campaigns_root.id))
        .unwrap();
    env.engine()
        .move_addons_to_folder(std::slice::from_ref(&w1_id), Some(&skins_single.id))
        .unwrap();
    assert_eq!(env.snap().folders.len(), 2);

    // Delete child with PromoteChildren moves w1_id up to campaigns_root without deleting VPKs
    env.engine()
        .delete_folder(&skins_single.id, FolderDeletePolicy::PromoteChildren)
        .unwrap();
    let after_del = env.snap();
    assert_eq!(after_del.folders.len(), 1);
    assert!([&w1_id, &p1_id, &p2_id]
        .iter()
        .all(|id| after_del.folders[0].addon_ids.contains(id)));

    // Tracked collection detects upstream removal diff on sync
    env.engine().track_collection(col_id, true).await.unwrap();
    env.bridge
        .insert_collection(collection_record(col_id, "Friday Pack", vec![7002, 7003]));
    let sync_report = env.engine().sync_workshop().await.unwrap();
    assert_eq!(sync_report.collection_diffs.len(), 1);
    assert_eq!(
        sync_report.collection_diffs[0].added_items,
        vec![WorkshopId(7003)]
    );
    assert_eq!(
        sync_report.collection_diffs[0].removed_items,
        vec![WorkshopId(7001)]
    );

    // Loadout profile toggles only loading/ addons cleanly
    env.save_profile("prof_clean", "Vanilla+ Campaign", vec![p1_id, p2_id]);
    let apply_report = env
        .engine()
        .apply_profile(&ProfileId("prof_clean".into()))
        .unwrap();
    assert_eq!(apply_report.disabled_count, 3);
    assert!(apply_report
        .batch
        .items
        .iter()
        .any(|i| i.addon_id == w1_id && i.outcome == AddonOperationOutcome::Applied));
    assert_eq!(apply_report.batch.refresh_error, None);
    for f in [
        "w1.vpk.disabled",
        "s1.vpk.disabled",
        "s2.vpk.disabled",
        "p1.vpk",
    ] {
        assert!(env.loading_dir.join(f).exists());
    }
}

#[tokio::test]
async fn existing_settings_default_to_https_for_catalog_and_covers_until_disabled() {
    let dir = tempdir().unwrap();
    let requests = Arc::new(AtomicUsize::new(0));
    let base_url = start_router(
        Router::new()
            .route(
                "/api/v1/items/search",
                get({
                    let requests = requests.clone();
                    move || async move {
                        requests.fetch_add(1, Ordering::Relaxed);
                        Json(SearchResponse {
                            items: vec![],
                            total: 0,
                            page: 1,
                            page_size: 30,
                            source: MetadataSource::CatalogServer,
                        })
                    }
                }),
            )
            .route(
                "/cover.jpg",
                get({
                    let requests = requests.clone();
                    move || async move {
                        requests.fetch_add(1, Ordering::Relaxed);
                        ([("content-type", "image/jpeg")], vec![0xff, 0xd8, 0xff])
                    }
                }),
            ),
    )
    .await;

    let paths = AppPaths::from_runtime_dir(dir.path());
    paths.ensure_dirs().unwrap();
    std::fs::write(
        &paths.settings_path,
        format!("loadingDir = 'addons'\nworkshopDir = 'addons/workshop'\ncatalogServerUrl = '{base_url}'\nsourceOrder = ['catalog-server']\n"),
    )
    .unwrap();
    let engine = L4aEngine::open_default(dir.path(), Arc::new(NullEventSink)).unwrap();
    let query = SearchQuery::default();
    let cover_url = format!("{base_url}/cover.jpg");
    assert!(engine.config().https_only);
    assert!(engine
        .search_workshop(&query)
        .await
        .unwrap_err()
        .to_string()
        .contains("HTTPS"));
    assert!(engine
        .fetch_workshop_cover(&cover_url)
        .await
        .unwrap_err()
        .to_string()
        .contains("HTTPS"));
    assert_eq!(requests.load(Ordering::Relaxed), 0);

    let config = engine
        .save_config(AppConfig {
            https_only: false,
            ..engine.config()
        })
        .unwrap();
    assert!(
        !l4a_core::load_config(&paths.settings_path)
            .unwrap()
            .https_only
    );
    assert_eq!(
        engine.search_workshop(&query).await.unwrap().source,
        MetadataSource::CatalogServer
    );
    assert_eq!(
        engine.fetch_workshop_cover(&cover_url).await.unwrap(),
        ("image/jpeg".to_string(), vec![0xff, 0xd8, 0xff])
    );

    engine
        .save_config(AppConfig {
            https_only: true,
            ..config
        })
        .unwrap();
    assert!(engine.search_workshop(&query).await.is_err());
    assert!(engine.fetch_workshop_cover(&cover_url).await.is_err());
    assert_eq!(requests.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn download_workflow_fetches_vpk_and_registers_addon_with_dummy() {
    let env = EngineTestEnv::new(true).with_cfg(|c| {
        c.max_download_retries = 0;
        c.enable_dummy_bypass = true;
        c.source_order = vec!["steamworks-sdk".into()];
    });
    let vpk_fixture = env.root.path().join("fixture.vpk");
    create_test_vpk(
        &vpk_fixture,
        "Remote Mod",
        "RemoteAuthor",
        false,
        None,
        b"remote-vpk-data",
    );
    let base_url = serve_bytes("/mod.vpk", std::fs::read(&vpk_fixture).unwrap()).await;

    let wid = WorkshopId(654321);
    env.insert_download_item(wid.0, "Remote Mod", format!("{base_url}/mod.vpk"), vec![]);

    let blocked = env.engine().download_workshop_item(wid).await.unwrap_err();
    assert!(
        matches!(blocked, CoreError::Workshop(WorkshopError::Network(msg)) if msg.contains("HTTPS"))
    );
    env.save_cfg(|c| c.https_only = false);

    let summary = env.engine().download_workshop_item(wid).await.unwrap();
    assert_eq!(summary.install_state, InstallState::Installed);
    assert!(summary.has_dummy_bypass);
    assert!(env.loading_dir.join("[654321] Remote Mod.vpk").exists());
    assert!(env.workshop_dir.join("654321.vpk").exists());
}

#[tokio::test]
async fn preview_rename_and_apply_reject_conflicts_without_clobbering_files() {
    let env = EngineTestEnv::new(false);
    env.vpk("a.vpk", "Same Name", None, b"a");
    env.vpk("b.vpk", "Same Name", None, b"b");
    let snap = env.scan();

    let rules = RenameRuleConfig {
        enable_workshop_id_prefix: false,
        enable_group_prefix: false,
        ..Default::default()
    };
    let preview = env.engine().preview_rename(&rules, &[]).unwrap();
    assert_eq!(preview.len(), 2);
    assert!(preview.iter().any(|p| p.conflict.is_some()));

    let report = env
        .engine()
        .apply_renames(&[
            (snap.addons[0].id.clone(), "Shared.vpk".into()),
            (snap.addons[1].id.clone(), "Shared.vpk".into()),
        ])
        .unwrap();
    assert_eq!(report.items[0].outcome, AddonOperationOutcome::NotAttempted);
    assert_code(&report.items[1].outcome, DesktopErrorCode::Conflict);
    assert!(env.loading_dir.join("a.vpk").exists() && env.loading_dir.join("b.vpk").exists());
}

#[tokio::test]
async fn web_api_sync_without_dependencies_does_not_erase_existing_deps() {
    let env = EngineTestEnv::new(true);
    env.vpk("110.vpk", "Parent", None, b"p");
    env.vpk("210.vpk", "Dep", None, b"d");
    let (wid_p, wid_d) = (WorkshopId(110), WorkshopId(210));
    env.insert_item(110, "Parent", 1000, vec![210]);
    env.insert_item(210, "Dep", 1000, vec![]);

    env.scan();
    env.engine().sync_workshop().await.unwrap();
    assert_eq!(env.db().list_active_dependencies(wid_p).unwrap().len(), 1);

    // Next sync returns SteamWebApi snapshot (which does not carry dependencies)
    let mut web_item = item_record(110, "Parent", 1500, vec![]);
    web_item.source = MetadataSource::SteamWebApi;
    env.bridge.insert_item(web_item);

    let report = env.engine().sync_workshop().await.unwrap();
    assert!(report.obsolete_dependencies.is_empty());
    assert_eq!(
        env.db()
            .list_active_dependencies(wid_p)
            .unwrap()
            .into_iter()
            .map(|d| d.workshop_id)
            .collect::<Vec<_>>(),
        vec![wid_d]
    );
}

#[tokio::test]
async fn reconcile_ignore_and_leave_persist_corrupted_skipped_and_move_back_cleans_dummy() {
    let env = EngineTestEnv::new(false).with_cfg(|c| c.enable_dummy_bypass = true);
    env.ws_vpk("500001.vpk", "Ignored Mod", None, b"v1");
    env.ws_vpk("500002.vpk", "Kept Mod", None, b"k1");

    assert_eq!(env.scan().open_issues.len(), 2);
    let (i1, i2) = (env.issue_id_for_wid(500001), env.issue_id_for_wid(500002));
    env.resolve(&i1, ReconcileAction::Ignore);
    env.resolve(&i2, ReconcileAction::LeaveInWorkshop);

    // Repeated scans keep both issues suppressed while disk files are unchanged
    assert!(env.scan().open_issues.is_empty());
    assert!(env.scan().open_issues.is_empty());

    // Changing 500001 on disk resurfaces the issue automatically
    env.ws_vpk("500001.vpk", "Ignored Mod", None, b"v2-modified");
    let resurfaced = env.scan();
    assert_eq!(resurfaced.open_issues.len(), 1);
    assert_eq!(
        resurfaced.open_issues[0].workshop_id,
        Some(WorkshopId(500001))
    );

    // Corrupted VPKs are recorded in physical_files only and never collide in addons table
    std::fs::write(env.loading_dir.join("broken1.vpk"), b"not-a-vpk").unwrap();
    std::fs::write(env.loading_dir.join("broken2.vpk"), b"also-broken").unwrap();
    let snap_corr = env.scan();
    assert_eq!(snap_corr.addons.len(), 2);
    assert!(!snap_corr.addons.iter().any(|a| a.id.0 == "hash:"));

    // URL extraction ignores appid=550 and extracts id=987654321
    assert_eq!(
        l4a_core::scanner::extract_workshop_id_from_url(
            "https://steamcommunity.com/sharedfiles/filedetails/?appid=550&id=987654321"
        ),
        Some(WorkshopId(987654321))
    );
    assert_eq!(
        l4a_core::scanner::extract_workshop_id_from_url(
            "https://steamcommunity.com/sharedfiles/filedetails/?appid=550"
        ),
        None
    );

    // Move back from loading/ to workshop/ restores {wid}.vpk name & enabled state and cleans dummy
    let aid_500001 = ws_id(500001);
    env.resolve(
        &resurfaced.open_issues[0].id,
        ReconcileAction::ImportToLoadingAndCreateDummy,
    );
    env.rename(&aid_500001, "Custom500001.vpk");
    env.toggle(&aid_500001, false);

    assert_eq!(
        env.move_dir(&aid_500001, AddonDirType::Workshop).items[0].outcome,
        AddonOperationOutcome::Applied
    );
    let back_snap = env.snap();
    let moved_back = back_snap
        .addons
        .iter()
        .find(|a| a.id == aid_500001)
        .unwrap();
    assert_eq!(moved_back.primary_dir, Some(AddonDirType::Workshop));
    assert!(moved_back.enabled);
    assert_eq!(moved_back.current_file_name.as_deref(), Some("500001.vpk"));
    assert!(env.workshop_dir.join("500001.vpk").exists());
    assert!(!env.loading_dir.join("Custom500001.vpk.disabled").exists());
    assert!(back_snap.open_issues.is_empty());
}

#[tokio::test]
async fn downloads_can_retry_after_invalid_data_and_an_install_transaction_error() {
    let env = EngineTestEnv::new(true).with_cfg(|c| {
        c.enable_dummy_bypass = true;
        c.https_only = false;
    });
    let fixture = env.root.path().join("fixture.vpk");
    create_test_vpk(&fixture, "Remote Mod", "Author", false, None, b"download");
    let body = Arc::new(Mutex::new(b"invalid VPK".to_vec()));
    let base_url = start_router(Router::new().route(
        "/mod.vpk",
        get({
            let body = body.clone();
            move || {
                let bytes = body.lock().unwrap().clone();
                async move { bytes }
            }
        }),
    ))
    .await;
    let wid = WorkshopId(654322);
    env.insert_download_item(wid.0, "Remote Mod", format!("{base_url}/mod.vpk"), vec![]);
    let dest = env.loading_dir.join("[654322] Remote Mod.vpk");
    let dummy = env.workshop_dir.join("654322.vpk");

    assert!(matches!(
        env.engine().download_workshop_item(wid).await,
        Err(CoreError::Vpk(_))
    ));
    assert!(!dest.exists());
    assert_eq!(env.db().list_tasks().unwrap()[0].status, TaskStatus::Failed);

    *body.lock().unwrap() = std::fs::read(&fixture).unwrap();
    env.sql(
        "CREATE TRIGGER fail_completion BEFORE UPDATE ON tasks
         WHEN NEW.status = 'completed' BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
    );
    assert!(env.engine().download_workshop_item(wid).await.is_err());
    assert!(!dest.exists() && !dummy.exists());
    assert!(env.db().get_workshop_snapshot(wid).unwrap().is_none());
    assert!(
        env.db().list_addons().unwrap().is_empty()
            && env.db().list_physical_files().unwrap().is_empty()
    );
    assert!(env
        .db()
        .list_tasks()
        .unwrap()
        .iter()
        .all(|t| t.status == TaskStatus::Failed));

    env.sql("DROP TRIGGER fail_completion");
    let installed = env.engine().download_workshop_item(wid).await.unwrap();
    assert!(installed.has_dummy_bypass);
    assert_eq!(
        std::fs::read(&dest).unwrap(),
        std::fs::read(&fixture).unwrap()
    );
    assert!(dummy.is_file());
    assert_eq!(
        env.db().list_tasks().unwrap()[0].status,
        TaskStatus::Completed
    );

    assert!(matches!(
        env.engine().download_workshop_item(wid).await,
        Err(CoreError::Conflict(_))
    ));
    std::fs::remove_file(&dest).unwrap();
    assert_eq!(
        env.db()
            .get_addon_by_workshop_id(wid)
            .unwrap()
            .unwrap()
            .install_state,
        InstallState::Installed
    );
    env.engine().download_workshop_item(wid).await.unwrap();
    assert!(dest.is_file());

    let new_loading = env.root.path().join("new-addons");
    env.save_cfg(|c| {
        c.loading_dir = new_loading.to_str().unwrap().into();
        c.workshop_dir = new_loading.join("workshop").to_str().unwrap().into();
        c.source_order = vec!["steamworks-sdk".into()];
    });
    let reinstalled = env.engine().download_workshop_item(wid).await.unwrap();
    assert_eq!(
        reinstalled.current_path.as_deref(),
        new_loading.join("[654322] Remote Mod.vpk").to_str()
    );
    assert_eq!(
        std::fs::read(&dest).unwrap(),
        std::fs::read(fixture).unwrap()
    );
}

#[tokio::test]
async fn downloads_respect_cancellation_and_files_created_during_transfer() {
    let env = EngineTestEnv::new(true).with_cfg(|c| c.https_only = false);
    let fixture = env.root.path().join("fixture.vpk");
    create_test_vpk(&fixture, "Remote Mod", "Author", false, None, b"download");
    let (requested, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let base_url = start_router(Router::new().route(
        "/mod.vpk",
        get({
            let (requested, release, bytes) = (
                requested.clone(),
                release.clone(),
                std::fs::read(&fixture).unwrap(),
            );
            move || {
                let (requested, release, bytes) =
                    (requested.clone(), release.clone(), bytes.clone());
                async move {
                    requested.notify_one();
                    release.notified().await;
                    bytes
                }
            }
        }),
    ))
    .await;
    let wid = WorkshopId(654323);
    env.insert_download_item(wid.0, "Remote Mod", format!("{base_url}/mod.vpk"), vec![]);
    let engine = env.engine().clone();
    let dest = env.loading_dir.join("[654323] Remote Mod.vpk");
    let download =
        |eng: Arc<L4aEngine>| tokio::spawn(async move { eng.download_workshop_item(wid).await });

    let first = download(engine.clone());
    tokio::time::timeout(Duration::from_secs(5), requested.notified())
        .await
        .unwrap();
    std::fs::write(&dest, b"outside writer").unwrap();
    release.notify_one();
    assert!(matches!(first.await.unwrap(), Err(CoreError::Conflict(_))));
    assert_eq!(std::fs::read(&dest).unwrap(), b"outside writer");
    std::fs::remove_file(&dest).unwrap();

    let second = download(engine.clone());
    tokio::time::timeout(Duration::from_secs(5), requested.notified())
        .await
        .unwrap();
    assert!(engine.cancel_download(wid));
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(5), second)
            .await
            .unwrap()
            .unwrap(),
        Err(CoreError::Workshop(WorkshopError::Cancelled))
    ));
    release.notify_one();
    assert!(!dest.exists());
    assert_eq!(
        engine.db().list_tasks().unwrap()[0].status,
        TaskStatus::Cancelled
    );
}

#[test]
fn batches_keep_successful_moves_and_reconcile_rejects_stale_issues() {
    let env = EngineTestEnv::new(false).with_cfg(|c| c.enable_dummy_bypass = true);
    let first = env.ws_vpk("791001.vpk", "First", None, b"first");
    let second = env.ws_vpk("791002.vpk.disabled", "Second", None, b"second");
    let conflict = env.workshop_dir.join("791002.vpk");
    let (first_bytes, second_bytes) = (
        std::fs::read(&first).unwrap(),
        std::fs::read(&second).unwrap(),
    );
    // A real file at the canonical Dummy path forces the second move to roll back.
    std::fs::write(&conflict, b"external occupant").unwrap();
    env.scan();
    env.sql(
        "CREATE TABLE test_inventory_refresh (path TEXT);
         CREATE TRIGGER count_scan_deletes AFTER DELETE ON physical_files BEGIN
             INSERT INTO test_inventory_refresh VALUES (OLD.path);
         END;",
    );
    let (a, b, c) = (ws_id(791001), ws_id(791002), ws_id(791003));
    let report = env
        .engine()
        .move_addons(
            &[a.clone(), a.clone(), b.clone(), c.clone()],
            AddonDirType::Loading,
        )
        .unwrap();
    assert_eq!(report.refresh_error, None);
    let wire = serde_json::to_value(&report).unwrap();
    assert_eq!(wire["items"].as_array().unwrap().len(), 3);
    assert_eq!(
        wire["items"][0],
        serde_json::json!({ "addonId": a, "status": "applied" })
    );
    assert_eq!(
        (
            &wire["items"][1]["addonId"],
            &wire["items"][1]["status"],
            &wire["items"][1]["error"]["code"]
        ),
        (
            &serde_json::json!(b),
            &serde_json::json!("failed"),
            &serde_json::json!("conflict")
        )
    );
    assert_eq!(
        wire["items"][2],
        serde_json::json!({ "addonId": c, "status": "not_attempted" })
    );
    assert!(wire.get("refreshError").is_none());
    assert_eq!(
        std::fs::read(env.loading_dir.join("791001.vpk")).unwrap(),
        first_bytes
    );
    assert_eq!(std::fs::read(&second).unwrap(), second_bytes);
    assert_eq!(std::fs::read(&conflict).unwrap(), b"external occupant");
    assert!(!env.loading_dir.join("791002.vpk.disabled").exists());
    assert_eq!(
        env.db().get_addon(&a).unwrap().unwrap().primary_dir,
        Some(AddonDirType::Loading)
    );
    assert_eq!(
        env.db().get_addon(&b).unwrap().unwrap().primary_dir,
        Some(AddonDirType::Workshop)
    );

    let replaced_rows: i64 = env
        .db_conn()
        .query_row("SELECT COUNT(*) FROM test_inventory_refresh", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        replaced_rows, 3,
        "the initial inventory is replaced once for the batch"
    );

    create_test_vpk(&first, "First", "Author", false, None, b"updated");
    env.scan();
    let older = env.issue_id(ReconcileIssueKind::DummyOverwrittenByGameUpdate);
    create_test_vpk(&first, "First", "Author", false, None, b"updated again");
    assert!(env
        .engine()
        .resolve_issue(&older, ReconcileAction::AdoptWorkshopUpdate)
        .is_err());
    assert_eq!(
        std::fs::read(env.loading_dir.join("791001.vpk")).unwrap(),
        first_bytes
    );
    let newer = env.issue_id(ReconcileIssueKind::DummyOverwrittenByGameUpdate);
    assert_ne!(newer, older);
    assert!(env
        .engine()
        .resolve_issue(&newer, ReconcileAction::RemoveOrphanDummy)
        .is_err());
    let new_bytes = std::fs::read(&first).unwrap();
    env.resolve(&newer, ReconcileAction::AdoptWorkshopUpdate);
    assert_eq!(
        std::fs::read(env.loading_dir.join("791001.vpk")).unwrap(),
        new_bytes
    );
}

#[test]
fn batch_toggle_reports_a_rolled_back_item_and_an_inventory_refresh_error() {
    let env = EngineTestEnv::new(false);
    for id in 810001..=810003 {
        env.vpk(&format!("{id}.vpk"), &id.to_string(), None, b"mod");
    }
    env.scan();
    env.sql(
        "CREATE TRIGGER fail_toggle BEFORE UPDATE OF enabled ON addons
         WHEN OLD.workshop_id = 810002 AND NEW.enabled != OLD.enabled BEGIN
             SELECT RAISE(ABORT, 'toggle failed');
         END;",
    );

    let (first, second, third) = (ws_id(810001), ws_id(810002), ws_id(810003));
    let report = env
        .engine()
        .toggle_addons(&[first.clone(), second.clone(), third], false, false)
        .unwrap();
    assert_eq!(report.refresh_error, None);
    assert_eq!(report.items[0].outcome, AddonOperationOutcome::Applied);
    assert_code(&report.items[1].outcome, DesktopErrorCode::Database);
    assert_eq!(report.items[2].outcome, AddonOperationOutcome::NotAttempted);
    assert!(env.loading_dir.join("810001.vpk.disabled").is_file());
    assert!(
        env.loading_dir.join("810002.vpk").is_file()
            && !env.loading_dir.join("810002.vpk.disabled").exists()
    );
    assert!(env.loading_dir.join("810003.vpk").is_file());

    env.sql(
        "DROP TRIGGER fail_toggle;
         CREATE TRIGGER fail_refresh BEFORE DELETE ON physical_files BEGIN
             SELECT RAISE(ABORT, 'refresh failed');
         END;",
    );
    let report = env
        .engine()
        .toggle_addons(&[first, second.clone()], false, false)
        .unwrap();
    assert_eq!(
        (&report.items[0].outcome, &report.items[1].outcome),
        (
            &AddonOperationOutcome::Unchanged,
            &AddonOperationOutcome::Applied
        )
    );
    assert_eq!(
        serde_json::to_value(&report).unwrap()["refreshError"]["code"],
        "database"
    );
    assert!(env.loading_dir.join("810002.vpk.disabled").is_file());
    assert!(!env.db().get_addon(&second).unwrap().unwrap().enabled);

    let new_name = "[810009] 本地模组.vpk";
    let renamed = env.rename(&second, new_name);
    assert_eq!(renamed.items[0].outcome, AddonOperationOutcome::Applied);
    assert!(renamed.refresh_error.is_some());

    env.sql("DROP TRIGGER fail_refresh;");
    let scanned = env.scan();
    let renamed_addon = scanned.addons.iter().find(|a| a.id == second).unwrap();
    assert_eq!(
        (
            renamed_addon.current_file_name.as_deref(),
            renamed_addon.workshop_id
        ),
        (Some(new_name), Some(WorkshopId(810002)))
    );
    let retried = env.toggle(&second, false);
    assert_eq!(retried.refresh_error, None);
    assert_eq!(retried.items[0].outcome, AddonOperationOutcome::Unchanged);
}

#[test]
fn delete_reports_restore_files_if_the_record_cannot_be_removed() {
    let env = EngineTestEnv::new(false).with_cfg(|c| c.enable_dummy_bypass = true);
    let workshop_file = env.ws_vpk("820001.vpk", "Delete", None, b"original");
    let original_bytes = std::fs::read(&workshop_file).unwrap();
    env.scan();
    let id = ws_id(820001);
    env.move_dir(&id, AddonDirType::Loading);
    let local_file = env.loading_dir.join("820001.vpk");
    let dummy_bytes = std::fs::read(&workshop_file).unwrap();

    assert_code(
        &env.del(&id, false, true).items[0].outcome,
        DesktopErrorCode::Conflict,
    );
    env.sql("CREATE TRIGGER fail_delete BEFORE DELETE ON addons BEGIN SELECT RAISE(ABORT, 'delete failed'); END;");
    let report = env.del(&id, true, true);
    assert_code(&report.items[0].outcome, DesktopErrorCode::Database);
    assert_eq!(report.refresh_error, None);
    assert_eq!(std::fs::read(&local_file).unwrap(), original_bytes);
    assert_eq!(std::fs::read(&workshop_file).unwrap(), dummy_bytes);

    env.sql("DROP TRIGGER fail_delete;");
    assert_eq!(
        env.del(&id, true, false).items[0].outcome,
        AddonOperationOutcome::Applied
    );
    assert!(!local_file.exists() && !workshop_file.exists());
    assert_eq!(
        env.db().get_addon(&id).unwrap().unwrap().install_state,
        InstallState::UninstalledKnown
    );
    assert_eq!(
        env.del(&id, false, true).items[0].outcome,
        AddonOperationOutcome::Applied
    );
    assert!(env.db().get_addon(&id).unwrap().is_none());
    assert_eq!(
        env.del(&id, false, true).items[0].outcome,
        AddonOperationOutcome::Unchanged
    );
}

#[test]
fn cached_images_require_a_regular_file_and_a_valid_cache_key() {
    let env = EngineTestEnv::new(false);
    let engine = env.engine();
    let cache = env.paths().image_cache_dir;
    for key in ["cover.jpg", "cover.jpeg", "cover.png", "cover.webp"] {
        std::fs::write(cache.join(key), b"cached image bytes").unwrap();
        assert_eq!(
            engine.read_cached_image(key).unwrap(),
            b"cached image bytes"
        );
    }
    std::fs::create_dir(cache.join("directory.png")).unwrap();
    for invalid in [
        "",
        ".",
        "..",
        "../cover.jpg",
        "sub/cover.jpg",
        "sub\\cover.jpg",
        "a..b.jpg",
        "cover\0.png",
        "cover.JPG",
        "cover.png.exe",
        "cover",
        "directory.png",
    ] {
        assert!(
            matches!(
                engine.read_cached_image(invalid),
                Err(CoreError::InvalidInput(_))
            ),
            "accepted {invalid:?}"
        );
    }
    let outside = env.root.path().join("outside.png");
    std::fs::write(&outside, b"outside cache").unwrap();
    assert!(matches!(
        engine.read_cached_image(outside.to_str().unwrap()),
        Err(CoreError::InvalidInput(_))
    ));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside, cache.join("alias.png")).unwrap();
        assert!(matches!(
            engine.read_cached_image("alias.png"),
            Err(CoreError::InvalidInput(_))
        ));
    }
    assert!(matches!(
        engine.read_cached_image("missing.webp"),
        Err(CoreError::NotFound(_))
    ));
}

#[test]
fn obsolete_dependency_deletion_checks_all_installed_parents() {
    let env = EngineTestEnv::new(false);
    let (parent, disabled_parent, dependency) =
        (WorkshopId(830001), WorkshopId(830002), WorkshopId(830003));
    for (wid, suffix) in [
        (parent, ""),
        (disabled_parent, ".disabled"),
        (dependency, ""),
    ] {
        env.vpk(
            &format!("{wid}.vpk{suffix}"),
            &format!("Addon {wid}"),
            None,
            b"payload",
        );
    }
    env.scan();
    for id in [parent, disabled_parent] {
        env.db()
            .upsert_workshop_snapshot(
                &item_record(id.0, "Parent", 1700000000, vec![dependency.0]),
                true,
            )
            .unwrap();
    }
    let error = env
        .engine()
        .safe_delete_obsolete_dependency(dependency, true, true)
        .unwrap_err();
    assert!(matches!(error, CoreError::Conflict(msg) if msg.contains("830001, 830002")));
    let dependency_path = env.loading_dir.join(format!("{dependency}.vpk"));
    assert!(
        dependency_path.is_file()
            && env
                .db()
                .get_addon_by_workshop_id(dependency)
                .unwrap()
                .is_some()
    );

    env.db()
        .upsert_workshop_snapshot(&item_record(parent.0, "Parent", 1700000001, vec![]), true)
        .unwrap();
    assert!(matches!(
        env.engine().safe_delete_obsolete_dependency(dependency, true, true),
        Err(CoreError::Conflict(msg)) if msg.contains("830002") && !msg.contains("830001")
    ));
    assert_eq!(
        env.del(&AddonId::from_workshop_id(disabled_parent), true, false)
            .items[0]
            .outcome,
        AddonOperationOutcome::Applied
    );
    assert_eq!(
        env.db().list_all_active_dependency_edges().unwrap(),
        vec![(disabled_parent, dependency)]
    );

    let report = env
        .engine()
        .safe_delete_obsolete_dependency(dependency, true, true)
        .unwrap();
    assert_eq!(
        (&report.items[0].outcome, &report.refresh_error),
        (&AddonOperationOutcome::Applied, &None)
    );
    assert!(
        !dependency_path.exists()
            && env
                .db()
                .get_addon_by_workshop_id(dependency)
                .unwrap()
                .is_none()
    );
    assert!(matches!(
        env.engine()
            .safe_delete_obsolete_dependency(dependency, true, true),
        Err(CoreError::NotFound(_))
    ));
}

#[test]
fn overwritten_dummy_issues_stay_open_with_bypass_disabled() {
    for policy in [
        GameUpdateDummyPolicy::AutoKeepLocalRegenerateDummy,
        GameUpdateDummyPolicy::AutoAdoptKeepCustomizations,
    ] {
        let env = EngineTestEnv::new(false).with_cfg(|c| {
            c.game_update_dummy_policy = policy;
            c.enable_dummy_bypass = false;
            c.auto_adopt_new_workshop_downloads = true;
        });
        let local = env.vpk("830004.vpk", "Local", None, b"local");
        let upstream = env.ws_vpk("830004.vpk", "Upstream", None, b"new update");
        let (local_bytes, upstream_bytes) = (
            std::fs::read(&local).unwrap(),
            std::fs::read(&upstream).unwrap(),
        );
        let snapshot = env.scan();
        assert_eq!(snapshot.open_issues.len(), 1);
        assert_eq!(
            snapshot.open_issues[0].kind,
            ReconcileIssueKind::DummyOverwrittenByGameUpdate
        );
        assert_eq!(std::fs::read(local).unwrap(), local_bytes);
        assert_eq!(std::fs::read(upstream).unwrap(), upstream_bytes);
    }
}

#[tokio::test]
async fn retracking_keeps_removed_members_and_sync_skips_manual_collections() {
    let env = EngineTestEnv::new(true);
    let (collection, absent, returns, kept) = (
        WorkshopId(840000),
        WorkshopId(840001),
        WorkshopId(840002),
        WorkshopId(840003),
    );
    let set_children = |children: Vec<WorkshopId>| {
        env.bridge.insert_collection(collection_record(
            collection,
            "Campaign collection",
            children.into_iter().map(|w| w.0).collect(),
        ));
    };
    set_children(vec![absent, returns, kept]);
    env.engine()
        .track_collection(collection, true)
        .await
        .unwrap();
    set_children(vec![kept]);
    assert_eq!(
        env.engine().sync_workshop().await.unwrap().collection_diffs[0].removed_items,
        vec![absent, returns]
    );

    set_children(vec![kept, returns]);
    let tracked = env
        .engine()
        .track_collection(collection, false)
        .await
        .unwrap();
    assert_eq!(
        (
            &tracked.member_workshop_ids,
            &tracked.removed_upstream_ids,
            tracked.auto_sync
        ),
        (&vec![kept, returns], &vec![absent], false)
    );
    let retracked = env
        .engine()
        .track_collection(collection, false)
        .await
        .unwrap();
    assert_eq!(retracked.removed_upstream_ids, tracked.removed_upstream_ids);

    set_children(vec![absent]);
    let report = env.engine().sync_workshop().await.unwrap();
    assert_eq!(report.checked_items, 0);
    assert!(report.collection_diffs.is_empty());
    assert_eq!(env.snap().collections, vec![retracked]);
}

#[test]
fn deleting_a_bundle_cascades_its_members_and_emits_a_snapshot_update() {
    let env = EngineTestEnv::new(false);
    env.vpk("850001.vpk", "Addon", None, b"payload");
    let aid = env.scan().addons[0].id.clone();
    let bundle = env
        .engine()
        .create_manual_bundle("Delete me".into(), vec![aid.clone()])
        .unwrap();
    let kept = env
        .engine()
        .create_manual_bundle("Keep me".into(), vec![aid.clone()])
        .unwrap();
    env.events.drain();
    env.engine().delete_bundle(&bundle.id).unwrap();
    assert_eq!(
        env.events.drain(),
        vec![CoreEvent::SnapshotUpdated {
            external_change: false
        }]
    );
    let snapshot = env.snap();
    assert_eq!(snapshot.bundles, vec![kept]);
    assert_eq!(snapshot.addons[0].id, aid);
    let members: i64 = env
        .db_conn()
        .query_row(
            "SELECT COUNT(*) FROM bundle_members WHERE bundle_id = ?1",
            [bundle.id.as_str()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(members, 0);
    assert!(matches!(
        env.engine().delete_bundle(&bundle.id),
        Err(CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn workshop_item_inspection_reports_removed_private_and_missing_items() {
    let env = EngineTestEnv::new(true);
    let active = env.insert_item(860001, "Available", 1700000000, vec![860002]);
    env.bridge.insert_outcome(WorkshopFetchOutcome::Removed {
        workshop_id: WorkshopId(860002),
        source: MetadataSource::SteamworksSdk,
        observed_at: Utc::now(),
        reason: None,
    });
    env.bridge
        .insert_outcome(WorkshopFetchOutcome::PrivateOrUnavailable {
            workshop_id: WorkshopId(860003),
            source: MetadataSource::SteamworksSdk,
            observed_at: Utc::now(),
            reason: None,
        });
    assert_eq!(
        env.engine()
            .fetch_workshop_item(active.workshop_id)
            .await
            .unwrap(),
        active
    );
    for id in [860002, 860003, 860004] {
        assert!(matches!(
            env.engine().fetch_workshop_item(WorkshopId(id)).await,
            Err(CoreError::NotFound(_))
        ));
    }
}

#[tokio::test]
async fn subscribed_workshop_ids_come_from_the_steam_bridge() {
    let env = EngineTestEnv::new(true);
    let ids = [WorkshopId(870002), WorkshopId(870001)];
    assert!(env
        .engine()
        .subscribed_workshop_ids()
        .await
        .unwrap()
        .is_empty());
    env.bridge.set_subscribed(
        ids.iter()
            .map(|id| SubscribedItemInfo {
                workshop_id: *id,
                item_state: vec!["subscribed".into()],
                install_folder: None,
                size_on_disk: None,
            })
            .collect(),
    );
    assert_eq!(env.engine().subscribed_workshop_ids().await.unwrap(), ids);

    let offline = EngineTestEnv::new(false);
    assert!(matches!(
        offline.engine().subscribed_workshop_ids().await,
        Err(CoreError::Workshop(WorkshopError::Unsupported(_)))
    ));
}

#[test]
fn deleting_part_clears_stale_auto_bundle_and_config_roundtrips_preferences() {
    let env = EngineTestEnv::new(false).with_cfg(|c| {
        c.addon_name_preference = AddonNamePreference::FileName;
        c.collapse_campaign_bundles = false;
    });
    env.vpk("sakura_1.vpk", "樱花战役", Some("m1"), b"part-1");
    env.vpk("sakura_2.vpk", "樱花战役", None, b"part-2");

    let snap = env.scan();
    assert_eq!(
        (snap.bundles.len(), snap.bundles[0].member_addon_ids.len()),
        (1, 2)
    );

    // Deleting one part immediately drops the 1-member auto-bundle without needing a manual rescan.
    env.del(&snap.addons[0].id, true, true);
    let after_delete = env.snap();
    assert_eq!(after_delete.addons.len(), 1);
    assert!(after_delete.bundles.is_empty());

    // Saving config writes valid TOML with scalar preferences preserved across Engine restarts.
    env.save_cfg(|c| {
        c.addon_name_preference = AddonNamePreference::FileName;
        c.collapse_campaign_bundles = false;
    });
    let reopened =
        L4aEngine::open_default(env.root.path().join("runtime"), Arc::new(NullEventSink)).unwrap();
    assert_eq!(
        reopened.config().addon_name_preference,
        AddonNamePreference::FileName
    );
    assert!(!reopened.config().collapse_campaign_bundles);
}

#[tokio::test]
async fn hydration_uses_web_api_without_sdk_and_legacy_urls_work_through_http_mirror() {
    let dir = tempdir().unwrap();
    let loading = dir.path().join("addons");
    std::fs::create_dir_all(&loading).unwrap();
    let fixture = dir.path().join("fixture.vpk");
    create_test_vpk(&fixture, "Remote Mod", "Mapper", false, None, b"remote");
    create_test_vpk(
        &loading.join("909901.vpk"),
        "Local Mod",
        "Mapper",
        false,
        None,
        b"local",
    );

    let cover = "http://cloud-3.steamusercontent.com/ugc/909901/cover.jpg";
    let file = "http://cloud-3.steamusercontent.com/ugc/909902/mod.vpk";
    let body = std::fs::read(&fixture).unwrap();
    let base_url = start_router(
        Router::new()
            .route(
                "/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
                post(move || async move {
                    Json(serde_json::json!({"response": {"publishedfiledetails": [
                        {"publishedfileid": "909901", "result": 1, "title": "Web API Mod", "preview_url": cover, "file_url": file},
                        {"publishedfileid": "909902", "result": 1, "title": "Remote Mod", "file_url": file}
                    ]}}))
                }),
            )
            .route("/ugc/909901/cover.jpg", get(|| async { ([("content-type", "image/jpeg")], vec![0xff, 0xd8, 0xff]) }))
            .route("/ugc/909902/mod.vpk", get(move || async move { body })),
    )
    .await;
    let mirror = Arc::new(MirrorRouter::from_rules(vec![serde_json::from_value(
        serde_json::json!({
            "rules": "cloud-3.steamusercontent.com",
            "target": base_url.strip_prefix("http://").unwrap(),
        }),
    )
    .unwrap()]));

    let bridge = Arc::new(MockSteamBridge::new(true));
    let mut steam_item = item_record(909901, "SDK Mod", 1_710_000_000, vec![]);
    steam_item.file_url = Some(file.into());
    bridge.insert_item(steam_item);
    let engine = make_web_api_engine(dir.path(), &loading, base_url, mirror, Some(bridge));
    engine.scan().unwrap();

    let wid = WorkshopId(909901);
    assert_eq!(engine.hydrate_missing_workshop_metadata().await.unwrap(), 1);
    let snapshot = engine.db().get_workshop_snapshot(wid).unwrap().unwrap();
    assert_eq!(
        (snapshot.source, snapshot.file_url.as_deref()),
        (MetadataSource::SteamWebApi, Some(file))
    );
    let cover_url = engine.snapshot().unwrap().addons[0]
        .cover_image
        .clone()
        .unwrap();
    assert_eq!(cover_url, cover);
    assert_eq!(
        engine.fetch_workshop_cover(&cover_url).await.unwrap(),
        ("image/jpeg".into(), vec![0xff, 0xd8, 0xff])
    );
    assert_eq!(
        engine
            .download_workshop_item(WorkshopId(909902))
            .await
            .unwrap()
            .install_state,
        InstallState::Installed
    );
    assert_eq!(
        engine.fetch_workshop_item(wid).await.unwrap().title,
        "SDK Mod"
    );
}

#[tokio::test]
async fn hydration_retries_web_api_item_timeouts_after_backoff() {
    let dir = tempdir().unwrap();
    let loading = dir.path().join("addons");
    std::fs::create_dir_all(&loading).unwrap();
    let wid = WorkshopId(909905);
    create_test_vpk(
        &loading.join(format!("{wid}.vpk")),
        "Local Mod",
        "Mapper",
        false,
        None,
        b"local",
    );

    let requests = Arc::new(AtomicUsize::new(0));
    let base_url = start_router(Router::new().route(
        "/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
        post({
            let requests = requests.clone();
            move || async move {
                let details = if requests.fetch_add(1, Ordering::SeqCst) == 0 {
                    serde_json::json!({"publishedfileid": wid.to_string(), "result": 16})
                } else {
                    serde_json::json!({"publishedfileid": wid.to_string(), "result": 1, "title": "Workshop Mod"})
                };
                Json(serde_json::json!({"response": {"publishedfiledetails": [details]}}))
            }
        }),
    ))
    .await;
    let engine = make_web_api_engine(
        dir.path(),
        &loading,
        base_url,
        Arc::new(MirrorRouter::empty()),
        None,
    );
    engine.scan().unwrap();

    assert_eq!(engine.hydrate_missing_workshop_metadata().await.unwrap(), 0);
    assert!(engine.db().get_workshop_snapshot(wid).unwrap().is_none());
    assert_eq!(engine.hydrate_missing_workshop_metadata().await.unwrap(), 0);
    assert_eq!(requests.load(Ordering::SeqCst), 1);

    engine.expire_hydration_backoff_for_test();
    engine.scan().unwrap();
    assert_eq!(engine.hydrate_missing_workshop_metadata().await.unwrap(), 1);
    let addon = engine.db().get_addon_by_workshop_id(wid).unwrap().unwrap();
    assert_eq!(
        (addon.remote_status, addon.workshop_title.as_deref()),
        (WorkshopItemStatus::Active, Some("Workshop Mod"))
    );
}

#[tokio::test]
async fn hydration_discards_stale_tombstones_and_backoff_after_catalog_change() {
    let env = EngineTestEnv::new(false);
    for (wid, title) in [(909903, "First Mod"), (909904, "Second Mod")] {
        env.vpk(&format!("{wid}.vpk"), title, None, b"local");
    }

    let (old_request, release_old) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let old_url = start_router(Router::new().route(
        "/api/v1/items/batch",
        post({
            let (old_request, release_old) = (old_request.clone(), release_old.clone());
            move || async move {
                old_request.notify_one();
                release_old.notified().await;
                let mut removed = item_record(909903, "Old Catalog", 1_710_000_000, vec![]);
                removed.status = WorkshopItemStatus::Removed;
                Json(BatchItemsResponse {
                    items: vec![removed],
                    missing_ids: vec![WorkshopId(909904)],
                })
            }
        }),
    ))
    .await;
    let new_url = serve_catalog_items(Arc::new(Mutex::new(vec![
        item_record(909903, "First From New Catalog", 1_720_000_000, vec![]),
        item_record(909904, "Second From New Catalog", 1_720_000_000, vec![]),
    ])))
    .await;
    let env = env.with_cfg(|c| {
        c.https_only = false;
        c.catalog_server_url = Some(old_url);
        c.source_order = vec!["catalog-server".into()];
    });
    env.engine().save_config(env.cfg.clone()).unwrap();
    env.scan();

    let engine = env.engine().clone();
    let hydration =
        tokio::spawn(async move { engine.hydrate_missing_workshop_metadata().await.unwrap() });
    tokio::time::timeout(Duration::from_secs(5), old_request.notified())
        .await
        .unwrap();
    env.save_cfg(|c| c.catalog_server_url = Some(new_url));
    assert_eq!(hydrate(&env).await, 0);
    release_old.notify_one();
    assert_eq!(hydration.await.unwrap(), 2);
    let snapshots = env.db().list_workshop_snapshots().unwrap();
    assert_eq!(
        snapshots[&WorkshopId(909903)].status,
        WorkshopItemStatus::Active
    );
    assert_eq!(
        snapshots[&WorkshopId(909903)].title,
        "First From New Catalog"
    );
    assert_eq!(
        snapshots[&WorkshopId(909904)].title,
        "Second From New Catalog"
    );
}

#[tokio::test]
async fn hydrates_missing_workshop_metadata_prefers_workshop_cover_and_caches_remote_image() {
    let env = EngineTestEnv::new(false);
    // Create two campaign parts in loading_dir with Workshop IDs in filename, plus a Steam-style sidecar JPG.
    env.vpk(
        "[910001] yama_main.vpk",
        "Yama",
        Some("l4d_yama_1"),
        b"yama-part-1",
    );
    env.vpk(
        "[910002] yama_assets.vpk",
        "Yama Assets",
        None,
        b"yama-part-2",
    );
    let jpeg_bytes = minimal_jpeg();
    std::fs::write(env.workshop_dir.join("910001.jpg"), &jpeg_bytes).unwrap();

    let mut main_item = item_record(
        910001,
        "Yama Campaign Remastered",
        1_710_000_000,
        vec![910002],
    );
    // Preserve the source URL so mirror routing can choose the connection protocol.
    main_item.preview_url =
        Some("http://cloud-3.steamusercontent.com/ugc/910001/preview.jpg".into());
    let asset_item = item_record(910002, "Yama Assets Pack", 1_710_000_000, vec![]);
    let catalog_url = serve_catalog_items(Arc::new(Mutex::new(vec![main_item, asset_item]))).await;

    let env = env.with_cfg(|c| {
        c.https_only = false;
        c.catalog_server_url = Some(catalog_url);
        c.source_order = vec!["catalog-server".into()];
    });
    env.engine().save_config(env.cfg.clone()).unwrap();
    env.scan();
    let before = env.addon_by_wid(910001);
    assert_eq!(
        (before.title.as_str(), before.workshop_title.as_deref()),
        ("Yama", None)
    );
    assert!(before
        .local_cover_image
        .as_deref()
        .is_some_and(|n| n.ends_with("_sidecar.jpg")));
    assert_eq!(before.cover_image, before.local_cover_image);

    assert_eq!(hydrate(&env).await, 2);
    // Second pass is a no-op once snapshots are hydrated.
    assert_eq!(hydrate(&env).await, 0);

    let after_snap = env.snap();
    let after = env.addon_by_wid(910001);
    assert_eq!(
        after.workshop_title.as_deref(),
        Some("Yama Campaign Remastered")
    );
    assert_eq!(after.addon_title.as_deref(), Some("Yama"));
    assert_eq!(after.title, "Yama Campaign Remastered");
    assert_eq!(
        after.cover_image.as_deref(),
        Some("http://cloud-3.steamusercontent.com/ugc/910001/preview.jpg")
    );
    assert_eq!(after.local_cover_image, before.local_cover_image);
    assert_eq!(
        (after_snap.bundles.len(), after_snap.bundles[0].kind),
        (1, BundleKind::DependencyGraph)
    );

    // Batch rename honors WorkshopTitle (default) vs AddonTitle preference.
    let rules = env.engine().config().rename_rules;
    assert_eq!(
        env.engine()
            .preview_rename(&rules, std::slice::from_ref(&after.id))
            .unwrap()[0]
            .target_file_name,
        "[910001] Yama Campaign Remastered.vpk"
    );
    env.save_cfg(|c| c.addon_name_preference = AddonNamePreference::AddonTitle);
    assert_eq!(
        env.engine()
            .preview_rename(&rules, std::slice::from_ref(&after.id))
            .unwrap()[0]
            .target_file_name,
        "[910001] Yama.vpk"
    );

    // Remote cover fetching persists valid images to disk cache, while HTML error pages disguised as image/jpeg are never cached.
    let (hits, poison_hits) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (hits_route, poison_route, jpeg_payload) = (hits.clone(), poison_hits.clone(), jpeg_bytes);
    let cover_server_url = start_router(
        Router::new()
            .route(
                "/ws-cover.jpg",
                get(move || {
                    let (hits_route, body) = (hits_route.clone(), jpeg_payload.clone());
                    async move {
                        hits_route.fetch_add(1, Ordering::SeqCst);
                        ([("content-type", "image/jpeg")], body)
                    }
                }),
            )
            .route(
                "/captive-portal.jpg",
                get(move || {
                    let poison_route = poison_route.clone();
                    async move {
                        poison_route.fetch_add(1, Ordering::SeqCst);
                        (
                            [("content-type", "image/jpeg")],
                            b"<html>Gateway Error</html>".to_vec(),
                        )
                    }
                }),
            ),
    )
    .await;
    let cover_url = format!("{cover_server_url}/ws-cover.jpg");
    let first_fetch = fetch_cover(&env, &cover_url).await;
    let second_fetch = fetch_cover(&env, &cover_url).await;
    assert_eq!(
        (
            first_fetch.0.as_str(),
            &first_fetch,
            hits.load(Ordering::SeqCst)
        ),
        ("image/jpeg", &second_fetch, 1)
    );

    let poison_url = format!("{cover_server_url}/captive-portal.jpg");
    let _ = fetch_cover(&env, &poison_url).await;
    let _ = fetch_cover(&env, &poison_url).await;
    // Must re-fetch because non-image HTML payload was not written to ws_cover_* disk cache.
    assert_eq!(poison_hits.load(Ordering::SeqCst), 2);
}

#[test]
fn scan_refreshes_legacy_sidecar_cover_without_changing_the_vpk() {
    let env = EngineTestEnv::new(false);
    env.vpk("920001.vpk", "Outpost", None, b"vpk");

    let jpeg = |pixel: [u8; 3]| {
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .encode(&pixel, 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        bytes
    };
    let original = jpeg([255, 0, 0]);
    let sidecar = env.workshop_dir.join("920001.jpg");
    std::fs::write(&sidecar, &original).unwrap();

    let mut addon = env.scan().addons.pop().unwrap();
    let vpk_hash = addon.content_hash.as_deref().unwrap();
    let legacy_key = format!("{}_sidecar.jpg", &vpk_hash[..16]);
    std::fs::write(env.paths().image_cache_dir.join(&legacy_key), original).unwrap();
    addon.cover_image = Some(legacy_key.clone());
    addon.local_cover_image = Some(legacy_key.clone());
    env.db().upsert_addon(&addon).unwrap();

    let replacement = jpeg([0, 0, 255]);
    std::fs::write(&sidecar, &replacement).unwrap();
    let refreshed = env.scan().addons.pop().unwrap();
    let new_key = refreshed.local_cover_image.as_deref().unwrap();
    assert_eq!(refreshed.content_hash, addon.content_hash);
    assert_ne!(new_key, legacy_key);
    assert_eq!(refreshed.cover_image.as_deref(), Some(new_key));
    assert_eq!(
        env.engine().read_cached_image(new_key).unwrap(),
        replacement
    );
    assert_eq!(
        env.scan().addons[0].local_cover_image.as_deref(),
        Some(new_key)
    );
}

#[tokio::test]
async fn hydration_sidecar_cover_utf8_category_and_ttl_regressions() {
    let env = EngineTestEnv::new(false);
    // 1. VPK scanned BEFORE Steam writes workshop/<wid>.jpg picks up the sidecar on an unchanged rescan.
    env.vpk("[920001] outpost.vpk", "Outpost", None, b"outpost-vpk");
    env.vpk(
        "[920002] transient.vpk",
        "Transient",
        None,
        b"transient-vpk",
    );

    let catalog_items = Arc::new(Mutex::new(Vec::new()));
    let catalog_url = serve_catalog_items(catalog_items.clone()).await;
    let env = env.with_cfg(|c| {
        c.https_only = false;
        c.catalog_server_url = Some(catalog_url);
        c.source_order = vec!["catalog-server".into()];
    });
    env.engine().save_config(env.cfg.clone()).unwrap();

    env.scan();
    assert_eq!(env.addon_by_wid(920001).local_cover_image, None);

    let jpg_bytes = minimal_jpeg();
    std::fs::write(env.workshop_dir.join("920001.jpg"), &jpg_bytes).unwrap();
    // Rescan without modifying outpost.vpk: must discover 920001.jpg sidecar!
    env.scan();
    let sidecar_key = env
        .addon_by_wid(920001)
        .local_cover_image
        .expect("sidecar discovered on unchanged scan");
    assert!(sidecar_key.ends_with("_sidecar.jpg"));

    // 2. Transient missing provider outcome backs off briefly, then retries once backoff expires.
    assert_eq!(hydrate(&env).await, 0);
    let mut item_920002 = item_record(920002, "Transient Hydrated", 1_720_000_000, vec![]);
    item_920002.tags = vec![];
    catalog_items.lock().unwrap().push(item_920002);
    // Still inside backoff window -> skipped
    assert_eq!(hydrate(&env).await, 0);
    // Backoff expires -> retried and hydrated!
    env.engine().expire_hydration_backoff_for_test();
    assert_eq!(hydrate(&env).await, 1);

    // 3. Non-ASCII invalid relative cover URL (where byte 7/8 fall inside multi-byte UTF-8 chars) never panics
    // and falls back to local_cover_image; also Workshop Sync snapshot is not overwritten by hydration.
    let mut item_920001 = item_record(920001, "Outpost Synced", 1_720_000_500, vec![]);
    item_920001.preview_url = Some("封面图片路径/preview.jpg".into());
    item_920001.tags = vec!["Weapons".into()];
    env.db()
        .upsert_workshop_snapshot(&item_920001, true)
        .unwrap();

    // Even if the provider has an older title, hydration keeps the synced snapshot.
    catalog_items.lock().unwrap().push(item_record(
        920001,
        "Stale Hydration Title",
        1_700_000_000,
        vec![],
    ));
    env.engine().expire_hydration_backoff_for_test();
    assert_eq!(hydrate(&env).await, 0);

    let a1_utf8 = env.addon_by_wid(920001);
    assert_eq!(a1_utf8.workshop_title.as_deref(), Some("Outpost Synced"));
    assert_eq!(a1_utf8.cover_image.as_deref(), Some(sidecar_key.as_str()));
    assert_eq!(a1_utf8.categories, vec!["Weapon".to_string()]);

    // 4. Unchanged scan + toggle must NOT persist Workshop-derived "Weapon" into local categories_json.
    env.scan();
    env.toggle(&a1_utf8.id, false);
    item_920001.tags = vec!["Survivors".into()];
    env.db()
        .upsert_workshop_snapshot(&item_920001, true)
        .unwrap();
    assert_eq!(
        env.addon_by_wid(920001).categories,
        vec!["Survivor".to_string()]
    );

    // 5. Expired cached Workshop covers revalidate with origin, and fall back to stale bytes when upstream is 503.
    let png_bytes = minimal_png();
    let (version_two, fail_upstream) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let redirect_location = Arc::new(Mutex::new(None));
    let hits = Arc::new(AtomicUsize::new(0));
    let (v2_r, fail_r, redir_r, hits_r, jpg_r, png_r) = (
        version_two.clone(),
        fail_upstream.clone(),
        redirect_location.clone(),
        hits.clone(),
        jpg_bytes.clone(),
        png_bytes.clone(),
    );
    let base_url = start_router(Router::new().route(
        "/rotating.img",
        get(move || {
            let (v2, fail, redirect, hits_route, jpg, png) = (
                v2_r.load(Ordering::SeqCst),
                fail_r.load(Ordering::SeqCst),
                redir_r.lock().unwrap().clone(),
                hits_r.clone(),
                jpg_r.clone(),
                png_r.clone(),
            );
            async move {
                hits_route.fetch_add(1, Ordering::SeqCst);
                if let Some(location) = redirect {
                    return (
                        axum::http::StatusCode::FOUND,
                        [("location", location)],
                        Vec::new(),
                    );
                }
                if fail {
                    return (
                        axum::http::StatusCode::SERVICE_UNAVAILABLE,
                        [("content-type", HeaderValue::from_static("text/plain"))],
                        b"upstream down".to_vec(),
                    );
                }
                if v2 {
                    (
                        axum::http::StatusCode::OK,
                        [("content-type", HeaderValue::from_static("image/png"))],
                        png,
                    )
                } else {
                    (
                        axum::http::StatusCode::OK,
                        [("content-type", HeaderValue::from_static("image/jpeg"))],
                        jpg,
                    )
                }
            }
        }),
    ))
    .await;

    let rotating_url = format!("{base_url}/rotating.img");
    assert_eq!(
        fetch_cover(&env, &rotating_url).await,
        ("image/jpeg".into(), jpg_bytes)
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let expire_cache = |cache_dir: &Path| {
        let expired_time = SystemTime::now() - Duration::from_secs(90_000);
        for entry in std::fs::read_dir(cache_dir).unwrap().flatten() {
            if entry.file_name().to_string_lossy().starts_with("ws_cover_") {
                std::fs::File::options()
                    .write(true)
                    .open(entry.path())
                    .unwrap()
                    .set_modified(expired_time)
                    .unwrap();
            }
        }
    };

    // Expire cache + switch origin to v2 PNG -> revalidates and updates cached format!
    let cache_dir = env.paths().image_cache_dir;
    expire_cache(&cache_dir);
    version_two.store(true, Ordering::SeqCst);
    assert_eq!(
        fetch_cover(&env, &rotating_url).await,
        ("image/png".into(), png_bytes.clone())
    );
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    // Expire cache again + origin returns 503 -> falls back to stale cached PNG!
    expire_cache(&cache_dir);
    fail_upstream.store(true, Ordering::SeqCst);
    assert_eq!(
        fetch_cover(&env, &rotating_url).await,
        ("image/png".into(), png_bytes.clone())
    );
    assert_eq!(hits.load(Ordering::SeqCst), 3);

    *redirect_location.lock().unwrap() = Some(HeaderValue::from_static("/rotating.img"));
    assert_eq!(
        fetch_cover(&env, &rotating_url).await,
        ("image/png".into(), png_bytes.clone())
    );
    assert!(hits.load(Ordering::SeqCst) > 4);

    let previous_hits = hits.load(Ordering::SeqCst);
    *redirect_location.lock().unwrap() =
        Some(HeaderValue::from_bytes(b"/rotating-\xe9.img").unwrap());
    assert_eq!(
        fetch_cover(&env, &rotating_url).await,
        ("image/png".into(), png_bytes)
    );
    assert_eq!(hits.load(Ordering::SeqCst), previous_hits + 1);
}

#[tokio::test]
async fn search_workshop_deduplicates_dependencies_and_hydrates_cached_titles() {
    let env = EngineTestEnv::new(true);
    let (parent_id, dep_id) = (WorkshopId(950001), WorkshopId(950002));
    let mut parent = item_record(
        parent_id.0,
        "Parent Campaign",
        1_700_000_000,
        vec![parent_id.0, dep_id.0, dep_id.0],
    );
    for dep in &mut parent.dependencies {
        dep.title = None;
    }
    env.bridge.insert_item(parent);
    env.db()
        .upsert_workshop_snapshot(
            &item_record(dep_id.0, "Cached Shared Materials", 1_700_000_000, vec![]),
            false,
        )
        .unwrap();

    let resp = env
        .engine()
        .search_workshop(&SearchQuery {
            query: Some("https://steamcommunity.com/sharedfiles/filedetails/?id=950001".into()),
            ..SearchQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(resp.items.len(), 1);
    let deps = &resp.items[0].dependencies;
    assert_eq!(
        (deps.len(), deps[0].workshop_id, deps[0].title.as_deref()),
        (1, dep_id, Some("Cached Shared Materials"))
    );
}

#[tokio::test]
async fn auto_rename_enforces_l4d2_128_byte_path_limit_and_host_os_snapshot() {
    let dir = tempdir().unwrap();
    let loading_dir = if dir.path().to_string_lossy().len() <= 70 {
        dir.path()
            .join("steamapps/common/Left 4 Dead 2/left4dead2/addons")
    } else {
        dir.path().join("addons")
    };
    let workshop_dir = loading_dir.join("workshop");
    std::fs::create_dir_all(&workshop_dir).unwrap();

    create_test_vpk(
        &loading_dir.join("raw.vpk"),
        &"超长中文战役标题".repeat(8),
        "Author",
        true,
        Some("m1"),
        b"payload",
    );
    let cfg = AppConfig {
        loading_dir: loading_dir.to_string_lossy().into_owned(),
        workshop_dir: workshop_dir.to_string_lossy().into_owned(),
        enable_dummy_bypass: false,
        ..Default::default()
    };
    let engine = make_engine(dir.path(), cfg, Arc::new(MockSteamBridge::new(false)));
    let snap = engine.scan().unwrap();
    assert_eq!(snap.host_os, std::env::consts::OS);
    let aid = snap.addons[0].id.clone();

    // Reject too-small non-zero max_filename_length on save_config
    let mut invalid_len_cfg = engine.config();
    invalid_len_cfg.rename_rules.max_filename_length = 4;
    assert!(matches!(
        engine.save_config(invalid_len_cfg),
        Err(CoreError::InvalidInput(_))
    ));

    // Even if a client sends measure_utf8_path_limit = false on non-Windows, save_config locks it to true.
    let mut next_cfg = engine.config();
    next_cfg.rename_rules.measure_utf8_path_limit = false;
    let saved = engine.save_config(next_cfg).unwrap();
    if cfg!(not(target_os = "windows")) {
        assert!(saved.rename_rules.measure_utf8_path_limit);
    }

    // Preview with measure_utf8_path_limit = false obeys the host's effective limit
    // (CP_ACP on Windows, locked UTF-8 on non-Windows).
    let mut rules = saved.rename_rules.clone();
    rules.measure_utf8_path_limit = false;
    let acp_preview = engine
        .preview_rename(&rules, std::slice::from_ref(&aid))
        .unwrap();
    assert_eq!(acp_preview.len(), 1);
    assert!(acp_preview[0].conflict.is_none());
    let acp_target_path = loading_dir.join(&acp_preview[0].target_file_name);
    assert!(
        l4a_core::ops::measure_path_bytes(
            &acp_target_path,
            saved.rename_rules.measure_utf8_path_limit
        ) <= l4a_protocol::L4D2_MAX_ADDON_PATH_BYTES,
        "target path {} exceeded {} bytes under active path limit",
        acp_target_path.display(),
        l4a_protocol::L4D2_MAX_ADDON_PATH_BYTES
    );

    // Enabling measure_utf8_path_limit enforces <= 127 UTF-8 bytes on all platforms including Windows.
    let mut utf8_cfg = engine.config();
    utf8_cfg.rename_rules.measure_utf8_path_limit = true;
    let utf8_saved = engine.save_config(utf8_cfg).unwrap();
    assert!(utf8_saved.rename_rules.measure_utf8_path_limit);
    let preview = engine
        .preview_rename(&utf8_saved.rename_rules, std::slice::from_ref(&aid))
        .unwrap();
    assert_eq!(preview.len(), 1);
    assert!(preview[0].conflict.is_none());
    let target_path = loading_dir.join(&preview[0].target_file_name);
    assert!(
        target_path.to_string_lossy().len() <= l4a_protocol::L4D2_MAX_ADDON_PATH_BYTES,
        "target path {} exceeded {} UTF-8 bytes",
        target_path.display(),
        l4a_protocol::L4D2_MAX_ADDON_PATH_BYTES
    );

    let report = engine
        .apply_renames(&[(aid, preview[0].target_file_name.clone())])
        .unwrap();
    assert_eq!(report.items[0].outcome, AddonOperationOutcome::Applied);
    assert!(target_path.is_file());
}

#[test]
fn scan_detects_vpk_content_tags_and_persists_idiomatic_weapon_setting() {
    let env = EngineTestEnv::new(false);
    write_vpk_entries(
        env.loading_dir.join("rochelle_voice_and_model.vpk"),
        &[
            (
                "addoninfo.txt",
                b"\"AddonInfo\" { \"addontitle\" \"Rochelle Anime\" }",
            ),
            ("models/survivors/survivor_producer.mdl", b"IDST"),
            ("sound/player/survivor/voice/producer/hello.wav", b"RIFF"),
        ],
    );
    write_vpk_entries(
        env.loading_dir.join("weapons_pack.vpk"),
        &[
            ("models/v_models/v_pumpshotgun.mdl", b"IDST"),
            ("models/v_models/v_silenced_smg.mdl", b"IDST"),
        ],
    );
    assert!(env.cfg.use_idiomatic_weapon_names);
    env.engine().save_config(env.cfg.clone()).unwrap();

    let snap1 = env.scan();
    let rochelle = snap1
        .addons
        .iter()
        .find(|a| a.title == "Rochelle Anime")
        .unwrap();
    assert_eq!(
        rochelle.content_tags,
        vec!["survivor:rochelle", "content:model", "content:sound"]
    );
    assert!(
        rochelle.categories.contains(&"Survivor".to_string())
            && rochelle.categories.contains(&"Audio".to_string())
    );

    let weapons = snap1
        .addons
        .iter()
        .find(|a| a.current_file_name.as_deref() == Some("weapons_pack.vpk"))
        .unwrap();
    assert_eq!(
        weapons.content_tags,
        vec![
            "weapon:pump_shotgun",
            "weapon:smg_silenced",
            "content:model"
        ]
    );
    assert!(weapons.categories.contains(&"Weapon".to_string()));

    // Unchanged rescan must preserve content_tags from SQLite.
    let snap2 = env.scan();
    assert_eq!(
        snap2
            .addons
            .iter()
            .find(|a| a.title == "Rochelle Anime")
            .unwrap()
            .content_tags,
        rochelle.content_tags
    );

    assert!(
        !env.save_cfg(|c| c.use_idiomatic_weapon_names = false)
            .use_idiomatic_weapon_names
    );
    assert!(!env.snap().config.use_idiomatic_weapon_names);
}

#[test]
fn campaign_part2_asset_packs_with_vgui_fonts_or_dialogue_stay_eligible_for_auto_bundle() {
    let env = EngineTestEnv::new(false);
    write_vpk_entries(
        env.loading_dir.join("chernobyl_part1.vpk"),
        &[
            ("addoninfo.txt", br#""AddonInfo" { "addontitle" "Chernobyl Part 1" "addonauthor" "ChernobylTeam" "addonContent_Campaign" "1" }"#),
            ("maps/l4d2_chernobyl_01.bsp", b"VBSP"),
            ("maps/l4d2_chernobyl_02.bsp", b"VBSP"),
        ],
    );
    // Part 2 includes custom non-props model + non-`poster_*` VGUI + font, and Part 3 includes
    // level props/skybox + campaign survivor voice dialogue without explicit addonContent_Survivor.
    write_vpk_entries(
        env.loading_dir.join("chernobyl_part2.vpk"),
        &[
            (
                "addoninfo.txt",
                br#""AddonInfo" { "addontitle" "Chernobyl Part 2" "addonauthor" "ChernobylTeam" }"#,
            ),
            ("models/chernobyl/helicopter.mdl", b"IDST"),
            ("materials/vgui/chernobyl_logo.vtf", b"VTF\0"),
            ("resource/chernobyl_font.ttf", b"TTF\0"),
        ],
    );
    write_vpk_entries(
        env.loading_dir.join("chernobyl_part3.vpk"),
        &[
            (
                "addoninfo.txt",
                br#""AddonInfo" { "addontitle" "Chernobyl Part 3" "addonauthor" "ChernobylTeam" }"#,
            ),
            ("models/props_chernobyl/reactor.mdl", b"IDST"),
            ("materials/skybox/chernobyl_bk.vtf", b"VTF\0"),
            (
                "sound/player/survivor/voice/nick/chernobyl_intro.wav",
                b"RIFF",
            ),
        ],
    );

    env.engine().save_config(env.cfg.clone()).unwrap();
    let snap = env.scan();
    let part2 = snap
        .addons
        .iter()
        .find(|a| a.title == "Chernobyl Part 2")
        .unwrap();
    assert!(
        !part2.categories.contains(&"UI".to_string()),
        "Part 2 misclassified: {:?}",
        part2.categories
    );
    assert!(
        snap.bundles.iter().any(|b| b.member_addon_ids.len() == 3),
        "Chernobyl Part 1/2/3 should remain grouped into a single campaign bundle: {:?}",
        snap.bundles
    );
}
