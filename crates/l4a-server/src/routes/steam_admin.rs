use super::{err_resp, spawn_detached, AdminActor, ApiResult, RouteState};
use axum::{extract::State, http::StatusCode, Json};
use l4a_protocol::{
    CatalogSteamStatus, SetRefreshTokenRequest, StartCredentialsAuthRequest, SteamAuthFlowStatus,
    SubmitSteamGuardRequest,
};

pub(super) async fn admin_steam_status(
    State(state): State<RouteState>,
    _actor: AdminActor,
) -> ApiResult<CatalogSteamStatus> {
    Ok(Json(state.server.upstream.status().await))
}

pub(super) async fn admin_steam_reconnect(
    State(state): State<RouteState>,
    _actor: AdminActor,
) -> ApiResult<CatalogSteamStatus> {
    let status = state
        .server
        .upstream
        .reconnect()
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(status))
}

pub(super) async fn admin_steam_start_qr(
    State(state): State<RouteState>,
    _actor: AdminActor,
) -> ApiResult<SteamAuthFlowStatus> {
    let flow = state
        .server
        .upstream
        .start_qr_auth()
        .await
        .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(flow))
}

pub(super) async fn admin_steam_start_credentials(
    State(state): State<RouteState>,
    _actor: AdminActor,
    Json(req): Json<StartCredentialsAuthRequest>,
) -> ApiResult<SteamAuthFlowStatus> {
    let flow = state
        .server
        .upstream
        .start_credentials_auth(req.account_name, req.password)
        .await
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(flow))
}

pub(super) async fn admin_steam_submit_guard(
    State(state): State<RouteState>,
    _actor: AdminActor,
    Json(req): Json<SubmitSteamGuardRequest>,
) -> ApiResult<SteamAuthFlowStatus> {
    let flow = state
        .server
        .upstream
        .submit_guard_code(&req.flow_id, &req.code)
        .await
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(flow))
}

pub(super) async fn admin_steam_set_token(
    State(state): State<RouteState>,
    AdminActor(actor): AdminActor,
    Json(req): Json<SetRefreshTokenRequest>,
) -> ApiResult<CatalogSteamStatus> {
    let account = req.account_name.trim().to_string();
    let status = spawn_detached(async move {
        let status = state
            .server
            .upstream
            .set_refresh_token(req.account_name, req.refresh_token)
            .await
            .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e.to_string()))?;

        state
            .audit(
                actor,
                "steam_auth_token",
                format!("绑定 Steam 账号 {account} Refresh Token"),
            )
            .await;
        Ok(status)
    })
    .await?;
    Ok(Json(status))
}

pub(super) async fn admin_steam_switch_anonymous(
    State(state): State<RouteState>,
    AdminActor(actor): AdminActor,
) -> ApiResult<CatalogSteamStatus> {
    let status = spawn_detached(async move {
        let status = state
            .server
            .upstream
            .switch_anonymous()
            .await
            .map_err(|e| err_resp(StatusCode::BAD_GATEWAY, e.to_string()))?;

        state
            .audit(
                actor,
                "steam_auth_anonymous",
                "切换回匿名 SteamKit CM 会话".into(),
            )
            .await;
        Ok(status)
    })
    .await?;
    Ok(Json(status))
}
