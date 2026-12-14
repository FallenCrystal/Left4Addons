use super::{bad_request, err_resp, internal_err, AdminActor, ApiError, ApiResult, RouteState};
use crate::config::ConfigUpdateError;
use crate::mcp;
use axum::{
    extract::State,
    http::{header::IF_MATCH, HeaderMap, StatusCode},
    Json,
};
use l4a_protocol::{CatalogMcpConfigDto, CatalogMcpStatus};

#[derive(Debug, thiserror::Error)]
#[error("{0}已变更，请获取最新配置后重新编辑")]
struct StaleMcpConfig(&'static str);

fn mcp_update_err(err: ConfigUpdateError) -> ApiError {
    match err {
        ConfigUpdateError::Invalid(cause) if cause.is::<StaleMcpConfig>() => {
            err_resp(StatusCode::PRECONDITION_FAILED, cause.to_string())
        }
        ConfigUpdateError::Invalid(cause) => bad_request(cause),
        ConfigUpdateError::Persist(cause) => internal_err(cause),
    }
}

pub(super) async fn admin_mcp_status(
    State(state): State<RouteState>,
    _actor: AdminActor,
) -> ApiResult<CatalogMcpStatus> {
    Ok(Json(state.server.mcp.status().await))
}

pub(super) async fn admin_update_mcp_config(
    State(state): State<RouteState>,
    AdminActor(actor): AdminActor,
    headers: HeaderMap,
    Json(dto): Json<CatalogMcpConfigDto>,
) -> ApiResult<CatalogMcpStatus> {
    let revision = headers.get(IF_MATCH).cloned().ok_or_else(|| {
        err_resp(
            StatusCode::PRECONDITION_REQUIRED,
            "保存 MCP 配置需要 If-Match 版本",
        )
    })?;
    let mcp = state.server.mcp.clone();
    state
        .run_audited(actor, "mcp_config_update", async move {
            let status = mcp
                .update_config(move |cfg| {
                    if revision.as_bytes() != mcp::config_revision(&cfg.to_admin_dto()).as_bytes() {
                        return Err(StaleMcpConfig("MCP 配置").into());
                    }
                    cfg.apply_admin_dto(&dto)
                })
                .await
                .map_err(mcp_update_err)?;
            let applied = &status.config;
            let reason = format!(
                "更新 MCP 配置: enabled={}, images={}, max_results={}, max_page={}",
                applied.enabled, applied.allow_images, applied.max_results, applied.max_page,
            );
            Ok((status, reason))
        })
        .await
        .map(Json)
}
