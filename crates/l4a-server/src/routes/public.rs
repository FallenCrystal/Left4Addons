use super::{err_resp, internal_err, ApiResult, RouteState, WorkshopIdPath, MAX_BATCH_SIZE};
use crate::db::ServerRepo;
use crate::sync::with_catalog_source;
use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use l4a_protocol::{
    BatchItemsRequest, BatchItemsResponse, WorkshopCollectionRecord, WorkshopId, WorkshopItemRecord,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;

#[derive(Debug, Default, Deserialize)]
pub(super) struct RefreshQuery {
    #[serde(default)]
    refresh: bool,
}

pub(super) async fn health(State(state): State<RouteState>) -> ApiResult<Value> {
    let total_items = match state.server.repo.try_cached_total_items() {
        Some(total) => total,
        None => state.db_read(ServerRepo::total_items_count).await?,
    };
    let steam = state.server.upstream.status().await;
    Ok(Json(json!({
        "status": "ok",
        "service": "l4a-server",
        "version": env!("CARGO_PKG_VERSION"),
        "items": total_items,
        "steamState": steam.connection_state,
    })))
}

pub(super) async fn get_item(
    State(state): State<RouteState>,
    WorkshopIdPath(wid): WorkshopIdPath,
    Query(query): Query<RefreshQuery>,
) -> ApiResult<WorkshopItemRecord> {
    let item = state
        .server
        .sync
        .resolve_single_item(wid, query.refresh)
        .await
        .map_err(internal_err)?
        .ok_or_else(|| err_resp(StatusCode::NOT_FOUND, format!("未找到工坊条目 {wid}")))?;
    Ok(Json(item))
}

pub(super) async fn batch_items(
    State(state): State<RouteState>,
    Json(req): Json<BatchItemsRequest>,
) -> ApiResult<BatchItemsResponse> {
    if req.ids.len() > MAX_BATCH_SIZE {
        return Err(err_resp(
            StatusCode::BAD_REQUEST,
            format!("单次批量查询最多支持 {MAX_BATCH_SIZE} 个条目"),
        ));
    }
    let mut seen = HashSet::with_capacity(req.ids.len());
    let deduped: Vec<WorkshopId> = req.ids.into_iter().filter(|id| seen.insert(*id)).collect();
    let resp = state
        .server
        .sync
        .resolve_batch(&deduped, req.force_refresh)
        .await
        .map_err(internal_err)?;
    Ok(Json(resp))
}

pub(super) async fn get_collection(
    State(state): State<RouteState>,
    WorkshopIdPath(cid): WorkshopIdPath,
    Query(query): Query<RefreshQuery>,
) -> ApiResult<WorkshopCollectionRecord> {
    let mut col = state
        .server
        .sync
        .resolve_collection(cid, query.refresh)
        .await
        .map_err(internal_err)?
        .ok_or_else(|| err_resp(StatusCode::NOT_FOUND, format!("未找到合集 {cid}")))?;
    col.items = col.items.into_iter().map(with_catalog_source).collect();
    Ok(Json(col))
}
