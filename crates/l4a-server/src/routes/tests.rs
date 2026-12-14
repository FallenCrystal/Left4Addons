use super::*;
use crate::config::{CatalogConfig, CatalogConfigStore};
use crate::upstream::MockWorkshopUpstream;
use axum::http::HeaderMap;
use l4a_protocol::{AdminChangePasswordRequest, CatalogSyncConfigPatch};
use std::future::{poll_fn, Future};
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

#[tokio::test]
async fn cancelled_sync_config_and_password_requests_finish_notify_and_audit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.toml");
    let mut config = CatalogConfig::default();
    config.admin.password = "fixture-admin-password".into();
    let store = Arc::new(CatalogConfigStore::new(Some(path.clone()), config));
    let state = RouteState {
        server: ServerState::with_components(
            store.clone(),
            Arc::new(ServerRepo::open_in_memory().unwrap()),
            Arc::new(MockWorkshopUpstream::new()),
        ),
    };

    // 1. Cancelled sync config update still wakes background workers and appends audit log.
    let (editing, wait_for_edit) = tokio::sync::oneshot::channel();
    let (release, wait_for_release) = tokio::sync::oneshot::channel();
    let hold_store = store.clone();
    let writer = tokio::task::spawn_blocking(move || {
        hold_store.update(|_| {
            editing.send(()).unwrap();
            let _ = wait_for_release.blocking_recv();
        })
    });
    wait_for_edit.await.unwrap();

    let mut headers = HeaderMap::new();
    headers.insert(
        "x-admin-token",
        HeaderValue::from_static("fixture-admin-password"),
    );
    let (mut parts, _) = Request::new(()).into_parts();
    parts.headers = headers.clone();
    let actor = AdminActor::from_request_parts(&mut parts, &state)
        .await
        .unwrap();

    let patch = CatalogSyncConfigPatch {
        enable_read_through: false,
        item_ttl_secs: 600,
        listing_recheck_ttl_secs: Some(3600),
        enable_incremental_sync: true,
        incremental_interval_secs: 90,
        incremental_pages_per_tick: 3,
        enable_backfill: false,
        backfill_interval_secs: 15,
        backfill_batch_size: 50,
    };
    let mut sync_req = Box::pin(admin::admin_update_sync_config(
        State(state.clone()),
        actor,
        Json(patch),
    ));
    assert!(poll_fn(|cx| Poll::Ready(sync_req.as_mut().poll(cx).is_pending())).await);
    drop(sync_req);
    release.send(()).unwrap();
    writer.await.unwrap().unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let entries = state.db_read(|repo| repo.list_audit_logs(5)).await.unwrap();
            if entries
                .iter()
                .any(|entry| entry.action == "sync_config_updated")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(state.server.config_store.get().sync.item_ttl_secs, 600);

    // 2. Cancelled password change still records the security audit log entry.
    let (editing, wait_for_edit) = tokio::sync::oneshot::channel();
    let (release, wait_for_release) = tokio::sync::oneshot::channel();
    let hold_store = store.clone();
    let writer = tokio::task::spawn_blocking(move || {
        hold_store.update(|_| {
            editing.send(()).unwrap();
            let _ = wait_for_release.blocking_recv();
        })
    });
    wait_for_edit.await.unwrap();

    let (mut parts, _) = Request::new(()).into_parts();
    parts.headers = headers.clone();
    let actor = AdminActor::from_request_parts(&mut parts, &state)
        .await
        .unwrap();

    let mut pw_req = Box::pin(auth::admin_change_password(
        State(state.clone()),
        actor,
        headers,
        Json(AdminChangePasswordRequest {
            current_password: "fixture-admin-password".into(),
            new_password: "updated-secure-password-123".into(),
        }),
    ));
    assert!(poll_fn(|cx| Poll::Ready(pw_req.as_mut().poll(cx).is_pending())).await);
    drop(pw_req);
    release.send(()).unwrap();
    writer.await.unwrap().unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let entries = state.db_read(|repo| repo.list_audit_logs(5)).await.unwrap();
            if entries
                .iter()
                .any(|entry| entry.action == "password_change")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let (persisted, _) = CatalogConfig::load_or_init(&path).unwrap();
    assert_eq!(persisted.admin.password, "updated-secure-password-123");
}
