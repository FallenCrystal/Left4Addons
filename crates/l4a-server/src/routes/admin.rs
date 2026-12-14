use super::{
    err_resp, internal_err, spawn_detached, AdminActor, ApiResult, RouteState, MAX_BATCH_SIZE,
};
use crate::db::ServerRepo;
use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use l4a_protocol::{
    AdminFetchUpstreamRequest, AdminFetchUpstreamResponse, AuditLogEntry, CatalogOverviewResponse,
    CatalogStats, CatalogSyncConfigPatch, CatalogSyncStatus,
};
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
pub(super) struct AuditQuery {
    limit: Option<usize>,
}

pub(super) async fn admin_overview(
    State(state): State<RouteState>,
    _actor: AdminActor,
) -> ApiResult<CatalogOverviewResponse> {
    let stats_fut = async {
        match state.server.repo.try_cached_stats() {
            Some(cached) => Ok(cached),
            None => state.db_admin_read(ServerRepo::stats).await,
        }
    };
    let (stats_res, steam, sync_res) = tokio::join!(
        stats_fut,
        state.server.upstream.status(),
        state.server.sync.status(),
    );
    let stats = stats_res?;
    let sync = sync_res.map_err(internal_err)?;
    let mcp = state.server.mcp.status().await;
    let cfg = state.server.config_store.get();

    Ok(Json(CatalogOverviewResponse {
        stats,
        steam,
        sync,
        mcp,
        config_path: state
            .server
            .config_store
            .path()
            .map(|p| p.display().to_string()),
        bind_addr: cfg.server.bind,
        db_path: cfg.server.db_path.display().to_string(),
    }))
}

pub(super) async fn admin_stats(
    State(state): State<RouteState>,
    _actor: AdminActor,
) -> ApiResult<CatalogStats> {
    let stats = match state.server.repo.try_cached_stats() {
        Some(cached) => cached,
        None => state.db_admin_read(ServerRepo::stats).await?,
    };
    Ok(Json(stats))
}

pub(super) async fn admin_list_audit(
    State(state): State<RouteState>,
    _actor: AdminActor,
    Query(query): Query<AuditQuery>,
) -> ApiResult<Vec<AuditLogEntry>> {
    let limit = query.limit.unwrap_or(200).clamp(1, 500);
    let list = state
        .db_admin_read(move |repo| repo.list_audit_logs(limit))
        .await?;
    Ok(Json(list))
}

pub(super) async fn admin_sync_status(
    State(state): State<RouteState>,
    _actor: AdminActor,
) -> ApiResult<CatalogSyncStatus> {
    let status = state.server.sync.status().await.map_err(internal_err)?;
    Ok(Json(status))
}

pub(super) async fn admin_update_sync_config(
    State(state): State<RouteState>,
    AdminActor(actor): AdminActor,
    Json(patch): Json<CatalogSyncConfigPatch>,
) -> ApiResult<CatalogSyncStatus> {
    let state_for_status = state.clone();
    spawn_detached(async move {
        let applied = state
            .server
            .config_store
            .update_async(move |cfg| cfg.sync.apply_patch(&patch))
            .await
            .map_err(internal_err)?
            .sync;
        state.server.sync.notify_config_changed();

        state
            .audit(
                actor,
                "sync_config_updated",
                format!(
                    "更新同步策略: read_through={}, ttl={}s, recheck={}s, incremental={}, backfill={}",
                    applied.enable_read_through,
                    applied.item_ttl_secs,
                    applied.listing_recheck_ttl_secs,
                    applied.enable_incremental_sync,
                    applied.enable_backfill
                ),
            )
            .await;
        Ok(())
    })
    .await?;

    let status = state_for_status
        .server
        .sync
        .status()
        .await
        .map_err(internal_err)?;
    Ok(Json(status))
}

pub(super) async fn admin_trigger_sync(
    State(state): State<RouteState>,
    _actor: AdminActor,
) -> ApiResult<CatalogSyncStatus> {
    state
        .server
        .sync
        .run_incremental_once()
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;
    let status = state.server.sync.status().await.map_err(internal_err)?;
    Ok(Json(status))
}

pub(super) async fn admin_reset_backfill_cursor(
    State(state): State<RouteState>,
    AdminActor(actor): AdminActor,
) -> ApiResult<CatalogSyncStatus> {
    let state_for_status = state.clone();
    spawn_detached(async move {
        state
            .server
            .sync
            .reset_backfill_cursor()
            .await
            .map_err(internal_err)?;
        state
            .audit(actor, "backfill_reset", "重置全量创意工坊游标为 *".into())
            .await;
        Ok(())
    })
    .await?;
    let status = state_for_status
        .server
        .sync
        .status()
        .await
        .map_err(internal_err)?;
    Ok(Json(status))
}

pub(super) async fn admin_fetch_upstream(
    State(state): State<RouteState>,
    _actor: AdminActor,
    Json(req): Json<AdminFetchUpstreamRequest>,
) -> ApiResult<AdminFetchUpstreamResponse> {
    if req.ids.len() > MAX_BATCH_SIZE {
        return Err(err_resp(
            StatusCode::BAD_REQUEST,
            format!("单次抓取最多支持 {MAX_BATCH_SIZE} 个 Workshop ID"),
        ));
    }
    let resp = state
        .server
        .sync
        .admin_force_fetch(&req.ids)
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(resp))
}
