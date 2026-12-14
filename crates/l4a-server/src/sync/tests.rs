use super::*;
use crate::config::CatalogConfig;
use crate::upstream::MockWorkshopUpstream;
use l4a_protocol::WorkshopFetchOutcome;
use tokio::sync::oneshot;
use tokio::time::Instant;

fn make_coordinator(
    repo: Arc<ServerRepo>,
    upstream: Arc<MockWorkshopUpstream>,
) -> Arc<CatalogSyncCoordinator> {
    CatalogSyncCoordinator::new(
        Arc::new(CatalogConfigStore::new(None, CatalogConfig::default())),
        repo,
        upstream,
    )
}

#[tokio::test]
async fn public_deadline_returns_cache_while_the_refresh_is_waiting_to_write() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
    repo.with_transaction(|tx| {
        tx.execute(
            "INSERT INTO workshop_items (workshop_id, file_type, status, title, file_url, source, fetched_at, last_verified_at)
             VALUES (1, 'item', 'active', 'Map', 'cached-link', 'steam_kit', ?1, ?1)",
            [Utc::now().to_rfc3339()],
        )?;
        Ok(())
    })
    .unwrap();
    let coordinator = make_coordinator(Arc::clone(&repo), Arc::new(MockWorkshopUpstream::new()));

    let (locked_tx, locked_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel();
    let hold_writer = tokio::task::spawn_blocking(move || {
        repo.with_transaction(|_| {
            let _ = locked_tx.send(());
            let _ = release_rx.blocking_recv();
            Ok(())
        })
    });
    locked_rx.await.unwrap();
    let item = tokio::time::timeout(
        Duration::from_secs(2),
        coordinator.resolve_single_until(
            WorkshopId(1),
            true,
            Instant::now() + Duration::from_millis(50),
        ),
    )
    .await
    .unwrap()
    .unwrap()
    .unwrap();
    assert_eq!(item.file_url.as_deref(), Some("cached-link"));
    release_tx.send(()).unwrap();
    hold_writer.await.unwrap().unwrap();
}

#[tokio::test]
async fn backfill_recovery_clears_last_sync_error_without_clearing_on_done_noop() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let coordinator = make_coordinator(Arc::clone(&repo), upstream.clone());

    upstream.set_fail_fetches(true);
    assert!(coordinator.run_backfill_step_once().await.is_err());
    assert!(coordinator
        .status()
        .await
        .unwrap()
        .last_sync_error
        .is_some());

    upstream.set_fail_fetches(false);
    assert_eq!(coordinator.run_backfill_step_once().await.unwrap(), 0);
    assert!(coordinator
        .status()
        .await
        .unwrap()
        .last_sync_error
        .is_none());

    upstream.set_fail_fetches(true);
    assert!(coordinator.run_incremental_once().await.is_err());
    assert!(coordinator
        .status()
        .await
        .unwrap()
        .last_sync_error
        .is_some());
    upstream.set_fail_fetches(false);
    assert_eq!(coordinator.run_backfill_step_once().await.unwrap(), 0);
    assert!(coordinator
        .status()
        .await
        .unwrap()
        .last_sync_error
        .is_some());
}

#[tokio::test]
async fn listing_recheck_wraps_cursor_within_a_single_tick_after_exact_batch_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
    let upstream = Arc::new(MockWorkshopUpstream::new());
    let old_time = Utc::now() - chrono::TimeDelta::hours(48);
    let item = WorkshopItemRecord {
        fetched_at: old_time,
        ..crate::test_sample_item(
            10,
            l4a_protocol::WorkshopItemStatus::Active,
            "Needs Recheck",
        )
    };
    repo.upsert_item(&item, false, true).unwrap();
    let mut refreshed = item;
    refreshed.fetched_at = Utc::now();
    upstream.insert_outcome(
        WorkshopId(10),
        WorkshopFetchOutcome::Found { item: refreshed },
    );

    let coordinator = make_coordinator(Arc::clone(&repo), upstream.clone());
    let mut cursor = Some((old_time.timestamp() + 10, WorkshopId(999)));
    coordinator
        .recheck_listings(&mut cursor, 86_400)
        .await
        .unwrap();
    assert_eq!(cursor, None);
    assert_eq!(upstream.fetch_count(WorkshopId(10)), 1);
}

#[tokio::test]
async fn status_cache_ignores_stale_data_version_at_same_write_seq() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("catalog.db");
    let repo = Arc::new(ServerRepo::open(&db_path).unwrap());
    let coordinator = make_coordinator(Arc::clone(&repo), Arc::new(MockWorkshopUpstream::new()));

    assert_eq!(
        coordinator.status().await.unwrap().high_water_time_updated,
        None
    );
    let stale_snapshot = coordinator
        .metrics
        .lock()
        .unwrap()
        .cached_state
        .clone()
        .expect("initial status must populate cached_state");

    rusqlite::Connection::open(&db_path)
        .unwrap()
        .execute(
            "INSERT INTO sync_state (key, value) VALUES (?1, ?2)",
            [STATE_INCREMENTAL_SCAN, r#"{"checkpoint":777}"#],
        )
        .unwrap();

    assert_eq!(
        coordinator.status().await.unwrap().high_water_time_updated,
        Some(777)
    );
    {
        let mut metrics = coordinator.metrics.lock().unwrap();
        apply_cached_status_snapshot(&mut metrics, repo.write_seq(), &stale_snapshot);
    }

    assert_eq!(
        coordinator.status().await.unwrap().high_water_time_updated,
        Some(777)
    );
    assert_eq!(
        coordinator
            .metrics
            .lock()
            .unwrap()
            .cached_state
            .as_ref()
            .and_then(|s| s.high_water),
        Some(777)
    );
}
