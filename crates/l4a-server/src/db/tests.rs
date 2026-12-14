use super::pool::{enable_wal, has_writable_sqlite_temp_dir};
use super::*;
use chrono::Utc;
use l4a_protocol::{WorkshopId, WorkshopItemRecord, WorkshopItemStatus};
use rusqlite::Connection;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn item_and_dependency_reads_share_a_wal_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let repo = ServerRepo::open(&dir.path().join("catalog.db")).unwrap();
    repo.with_transaction(|tx| {
        tx.execute_batch(
            "INSERT INTO workshop_items
                (workshop_id, file_type, status, title, file_url, source, fetched_at, last_verified_at)
             VALUES (1, 'item', 'active', 'Map', 'old-link', 'steam_kit', datetime('now'), datetime('now'));
             INSERT INTO workshop_item_dependencies
                (parent_workshop_id, dep_workshop_id, updated_at) VALUES (1, 10, datetime('now'));",
        )?;
        Ok(())
    })
    .unwrap();

    repo.with_read_snapshot(|snapshot| {
        let url: String = snapshot.query_row(
            "SELECT file_url FROM workshop_items WHERE workshop_id = 1",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(url, "old-link");
        repo.with_transaction(|tx| {
            tx.execute_batch(
                "UPDATE workshop_items SET file_url = 'new-link' WHERE workshop_id = 1;
                 UPDATE workshop_item_dependencies SET dep_workshop_id = 20 WHERE parent_workshop_id = 1;",
            )?;
            Ok(())
        })?;
        let item = ServerRepo::get_item_with_conn(snapshot, WorkshopId(1))?
            .unwrap()
            .record;
        assert_eq!(item.file_url.as_deref(), Some("old-link"));
        assert_eq!(item.dependencies[0].workshop_id, WorkshopId(10));
        Ok(())
    })
    .unwrap();
    let item = repo.get_item(WorkshopId(1)).unwrap().unwrap().record;
    assert_eq!(item.file_url.as_deref(), Some("new-link"));
    assert_eq!(item.dependencies[0].workshop_id, WorkshopId(20));
}

#[test]
fn reader_pool_isolates_slow_query_and_interrupt_recovers_connection() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
    assert_eq!(repo.reader_pool_size(), DEFAULT_READER_POOL_SIZE);
    repo.with_transaction(|tx| {
        tx.execute(
            "INSERT INTO workshop_items
                (workshop_id, file_type, status, title, source, fetched_at, last_verified_at, catalog_indexed, is_listed)
             VALUES (42, 'item', 'active', 'Fast Item', 'steam_kit', datetime('now'), datetime('now'), 1, 1)",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    let slow_readers = DEFAULT_READER_POOL_SIZE - 1;
    let started = Arc::new(AtomicUsize::new(0));
    let mut tokens = Vec::new();
    let mut handles = Vec::new();

    for _ in 0..slow_readers {
        let repo = Arc::clone(&repo);
        let started = Arc::clone(&started);
        let token = QueryCancelToken::new();
        tokens.push(token.clone());
        handles.push(std::thread::spawn(move || {
            repo.with_cancellable_read_snapshot(&token, |snapshot| {
                started.fetch_add(1, Ordering::Release);
                let count: i64 = snapshot.query_row(
                    "WITH RECURSIVE cnt(x) AS (
                         SELECT 1
                         UNION ALL
                         SELECT x + 1 FROM cnt WHERE x < 100000000
                     )
                     SELECT COUNT(*) FROM cnt",
                    [],
                    |r| r.get(0),
                )?;
                Ok(count)
            })
        }));
    }

    let wait_start = Instant::now();
    while started.load(Ordering::Acquire) < slow_readers {
        assert!(
            wait_start.elapsed() < Duration::from_secs(5),
            "timed out waiting for slow reader threads to start"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    // Fast reads must run immediately on the remaining idle readers in the pool.
    let probe_start = Instant::now();
    assert_eq!(repo.total_items_count().unwrap(), 1);
    let item = repo.get_item(WorkshopId(42)).unwrap().unwrap().record;
    assert_eq!(item.title, "Fast Item");
    let stats = repo.stats().unwrap();
    assert_eq!(stats.total_items, 1);
    assert_eq!(stats.active_items, 1);
    assert!(
        probe_start.elapsed() < Duration::from_secs(2),
        "fast reads stalled behind slow readers: {:?}",
        probe_start.elapsed()
    );

    // Cancel all long-running queries and confirm immediate sqlite3_interrupt unwinding.
    let cancel_start = Instant::now();
    for token in &tokens {
        token.cancel();
    }
    for handle in handles {
        let err = handle
            .join()
            .expect("slow reader thread panicked")
            .expect_err("expected slow query to be interrupted");
        assert_eq!(
            err.downcast_ref::<QueryAbortedError>(),
            Some(&QueryAbortedError::Cancelled)
        );
    }
    assert!(
        cancel_start.elapsed() < Duration::from_secs(5),
        "interrupted queries took too long to exit: {:?}",
        cancel_start.elapsed()
    );

    // Reuse every reader in the pool to confirm no lingering interrupt or transaction state.
    for _ in 0..(DEFAULT_READER_POOL_SIZE * 2) {
        assert_eq!(repo.total_items_count().unwrap(), 1);
        assert_eq!(
            repo.get_item(WorkshopId(42)).unwrap().unwrap().record.title,
            "Fast Item"
        );
    }
}

#[test]
fn cancellable_search_and_unbounded_sort_match_bounded_results() {
    let repo = ServerRepo::open_in_memory().unwrap();
    let now = Utc::now();
    for i in 1..=20u64 {
        let record = WorkshopItemRecord {
            workshop_id: WorkshopId(1000 + i),
            file_type: l4a_protocol::WorkshopFileType::Item,
            status: WorkshopItemStatus::Active,
            title: format!("BroadKeyword Map {i}"),
            description: None,
            creator_steam_id: None,
            creator_name: None,
            preview_url: None,
            previews: Vec::new(),
            file_url: None,
            file_size: None,
            time_created: Some(1_700_000_000 + i as i64),
            time_updated: Some(1_700_000_100 + ((21 - i) as i64)),
            tags: Vec::new(),
            dependencies: Vec::new(),
            collection_children: Vec::new(),
            subscriptions: Some(i * 10),
            favorites: None,
            source: l4a_protocol::MetadataSource::SteamKit,
            fetched_at: now,
        };
        repo.upsert_item(&record, false, true).unwrap();
    }

    for sort_name in ["subscriptions", "updated", "newest", "relevance", "title"] {
        let query = l4a_protocol::SearchQuery {
            query: Some("BroadKeyword".to_string()),
            tag: None,
            status: None,
            sort: Some(sort_name.to_string()),
            page: 1,
            page_size: 20,
            language: None,
            search_target: None,
            file_type: None,
            search_source: None,
        };

        let cancelled = QueryCancelToken::new();
        cancelled.cancel();
        let err = repo
            .search_cancellable(&query, true, &cancelled)
            .expect_err("pre-cancelled search must abort");
        assert_eq!(
            err.downcast_ref::<QueryAbortedError>(),
            Some(&QueryAbortedError::Cancelled)
        );

        let bounded = repo.search(&query, true).unwrap();
        let bounded_ids: Vec<_> = bounded.items.iter().map(|it| it.workshop_id).collect();
        assert_eq!(bounded_ids.len(), 20, "sort={sort_name}");

        let mut page2_query = query.clone();
        page2_query.page = 2;
        page2_query.page_size = 5;
        let page2 = repo.search(&page2_query, true).unwrap();
        let page2_ids: Vec<_> = page2.items.iter().map(|it| it.workshop_id).collect();
        assert_eq!(page2.total, 20, "sort={sort_name}");
        assert_eq!(page2_ids, bounded_ids[5..10], "sort={sort_name} page 2");
    }
}

#[test]
fn progress_handler_aborts_statement_started_after_cancel_signal() {
    let repo = ServerRepo::open_in_memory().unwrap();
    let token = QueryCancelToken::new();
    let started = Instant::now();
    let err = repo
        .with_cancellable_read_snapshot(&token, |snapshot| {
            // Cancel AFTER snapshot binding and BEFORE starting the SQLite statement:
            // SQLite clears `sqlite3_interrupt` when a new statement starts, so this
            // directly verifies `sqlite3_progress_handler` catches the cancellation.
            token.cancel();
            let count: i64 = snapshot.query_row(
                "WITH RECURSIVE cnt(x) AS (
                     SELECT 1
                     UNION ALL
                     SELECT x + 1 FROM cnt WHERE x < 100000000
                 )
                 SELECT COUNT(*) FROM cnt",
                [],
                |r| r.get(0),
            )?;
            Ok(count)
        })
        .expect_err("progress handler must abort statement started after cancel");

    assert_eq!(
        err.downcast_ref::<QueryAbortedError>(),
        Some(&QueryAbortedError::Cancelled)
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "progress handler took too long to abort: {:?}",
        started.elapsed()
    );
    // Verify the progress handler was uninstalled and subsequent reads succeed cleanly.
    assert_eq!(repo.total_items_count().unwrap(), 0);
}

#[test]
fn poisoned_writer_does_not_hang_external_data_version_or_reader_stats() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ServerRepo::open(&dir.path().join("catalog.db")).unwrap());
    assert_eq!(repo.stats().unwrap().total_items, 0);

    let poison_repo = Arc::clone(&repo);
    let handle = std::thread::spawn(move || {
        let _ = poison_repo.with_transaction(|_| -> anyhow::Result<()> {
            panic!("simulated panic while holding writer mutex");
        });
    });
    assert!(handle.join().is_err());

    let (tx, rx) = mpsc::channel();
    let check_repo = Arc::clone(&repo);
    std::thread::spawn(move || {
        let ext = check_repo.external_data_version();
        let cached = check_repo.try_cached_stats();
        let stats = check_repo.stats().unwrap();
        let _ = tx.send((ext, cached, stats));
    });

    let (ext, cached, stats) = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("reader probe hung on poisoned writer mutex");
    assert!(ext.is_none());
    assert!(cached.is_none());
    assert_eq!(stats.total_items, 0);
}

#[test]
fn wal_setup_retries_an_immediate_busy_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.db");
    let mut reader = Connection::open(&path).unwrap();
    reader
        .execute_batch("CREATE TABLE sample (id INTEGER);")
        .unwrap();
    let snapshot = reader.transaction().unwrap();
    snapshot
        .query_row("SELECT COUNT(*) FROM sample", [], |r| r.get::<_, i64>(0))
        .unwrap();

    let (busy_tx, busy_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        let conn = Connection::open(path).unwrap();
        conn.busy_timeout(Duration::ZERO).unwrap();
        let err = conn.pragma_update(None, "journal_mode", "WAL").unwrap_err();
        assert_eq!(
            err.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy)
        );
        busy_tx.send(()).unwrap();
        result_tx.send(enable_wal(&conn)).unwrap();
    });

    busy_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let before_release = result_rx.recv_timeout(Duration::from_millis(60));
    drop(snapshot);
    assert!(matches!(
        before_release,
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    result_rx
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    writer.join().unwrap();
}

#[test]
fn file_backed_connections_use_file_temp_store_and_restore_full_sync() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("catalog.db");
    let repo = ServerRepo::open(&db_path).unwrap();

    let writer = repo.writer.lock().unwrap();
    let writer_sync: i64 = writer
        .query_row("PRAGMA synchronous", [], |r| r.get(0))
        .unwrap();
    let writer_temp_store: i64 = writer
        .query_row("PRAGMA temp_store", [], |r| r.get(0))
        .unwrap();
    drop(writer);
    assert_eq!(writer_sync, 2, "writer must restore synchronous=FULL (2)");
    if has_writable_sqlite_temp_dir() {
        assert_eq!(
            writer_temp_store, 1,
            "writer must use temp_store=FILE (1) when a writable temp dir exists"
        );
    }

    let reader = repo.lock_reader().unwrap();
    let reader_temp_store: i64 = reader
        .query_row("PRAGMA temp_store", [], |r| r.get(0))
        .unwrap();
    if has_writable_sqlite_temp_dir() {
        assert_eq!(
            reader_temp_store, 1,
            "reader must use temp_store=FILE (1) when a writable temp dir exists"
        );
    }
}
