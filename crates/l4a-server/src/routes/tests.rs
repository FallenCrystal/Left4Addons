use super::*;
use crate::config::{CatalogConfig, CatalogConfigStore};
use crate::upstream::MockWorkshopUpstream;
use axum::http::HeaderMap;
use l4a_protocol::{AdminChangePasswordRequest, CatalogSyncConfigPatch};
use std::future::{poll_fn, Future};
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

async fn hold_and_cancel_store_write<F, Fut>(
    store: &Arc<CatalogConfigStore>,
    state: &RouteState,
    action: &'static str,
    build_future: F,
) where
    F: FnOnce() -> Fut,
    Fut: Future,
{
    let (editing, wait_for_edit) = tokio::sync::oneshot::channel();
    let (release, wait_for_release) = tokio::sync::oneshot::channel();
    let hold_store = Arc::clone(store);
    let writer = tokio::task::spawn_blocking(move || {
        hold_store.update(|_| {
            editing.send(()).unwrap();
            let _ = wait_for_release.blocking_recv();
        })
    });
    wait_for_edit.await.unwrap();

    let mut req = Box::pin(build_future());
    assert!(poll_fn(|cx| Poll::Ready(req.as_mut().poll(cx).is_pending())).await);
    drop(req);
    release.send(()).unwrap();
    writer.await.unwrap().unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let entries = state.db_read(|repo| repo.list_audit_logs(5)).await.unwrap();
            if entries.iter().any(|entry| entry.action == action) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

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

    let mut headers = HeaderMap::new();
    headers.insert(
        "x-admin-token",
        HeaderValue::from_static("fixture-admin-password"),
    );
    let admin_actor = || async {
        let (mut parts, _) = Request::new(()).into_parts();
        parts.headers = headers.clone();
        AdminActor::from_request_parts(&mut parts, &state)
            .await
            .unwrap()
    };

    let actor = admin_actor().await;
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
    hold_and_cancel_store_write(&store, &state, "sync_config_updated", || {
        admin::admin_update_sync_config(State(state.clone()), actor, Json(patch))
    })
    .await;
    assert_eq!(state.server.config_store.get().sync.item_ttl_secs, 600);

    let actor = admin_actor().await;
    hold_and_cancel_store_write(&store, &state, "password_change", || {
        auth::admin_change_password(
            State(state.clone()),
            actor,
            headers.clone(),
            Json(AdminChangePasswordRequest {
                current_password: "fixture-admin-password".into(),
                new_password: "updated-secure-password-123".into(),
            }),
        )
    })
    .await;
    let (persisted, _) = CatalogConfig::load_or_init(&path).unwrap();
    assert_eq!(persisted.admin.password, "updated-secure-password-123");
}
